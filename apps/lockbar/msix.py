#!/usr/bin/env python3
"""msix.py <folder> <out.msix>: an unsigned MSIX package, uncompressed (makeappx doesn't run under Wine 9)."""
import base64, hashlib, os, sys, zipfile
from xml.sax.saxutils import quoteattr
src, out = sys.argv[1:]
names = sorted(os.path.relpath(os.path.join(d, f), src).replace(os.sep, '/') for d, _, fs in os.walk(src) for f in fs)
names.remove('AppxManifest.xml'); names.append('AppxManifest.xml')
assert all(c.isalnum() or c in '-_./' for n in names for c in n), 'names would need escaping'
types = {'exe': 'application/x-msdownload', 'dll': 'application/x-msdownload', 'png': 'image/png', 'txt': 'text/plain', 'xml': 'application/vnd.ms-appx.manifest+xml'}
B = 65536
blocks = []
with zipfile.ZipFile(out, 'w', zipfile.ZIP_STORED) as z:
    def put(n, data):
        z.writestr(zipfile.ZipInfo(n, (2026, 12, 22, 12, 0, 0)), data)
    for n in names:
        data = open(os.path.join(src, n), 'rb').read()
        put(n, data)
        h = ''.join('<Block Hash="%s"/>' % base64.b64encode(hashlib.sha256(data[i:i + B]).digest()).decode() for i in range(0, len(data), B))
        blocks.append('<File Name=%s Size="%d" LfhSize="%d">%s</File>' % (quoteattr(n.replace('/', '\\')), len(data), 30 + len(n), h))
    head = '<?xml version="1.0" encoding="UTF-8" standalone="no"?>\r\n'
    put('AppxBlockMap.xml', (head + '<BlockMap xmlns="http://schemas.microsoft.com/appx/2010/blockmap" HashMethod="http://www.w3.org/2001/04/xmlenc#sha256">' + ''.join(blocks) + '</BlockMap>').encode())
    ext = sorted({n.rsplit('.', 1)[1] for n in names})
    put('[Content_Types].xml', (head + '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">' + ''.join('<Default Extension="%s" ContentType="%s"/>' % (e, types[e]) for e in ext)
        + '<Override PartName="/AppxBlockMap.xml" ContentType="application/vnd.ms-appx.blockmap+xml"/></Types>').encode())

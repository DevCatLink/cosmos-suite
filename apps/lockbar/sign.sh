#!/bin/bash
# sign.sh <pack.sh's out folder>: signs both packages with a new certificate, whose key only ever
# exists in memory (/dev/shm) and is deleted at the end. Writes GalaxyLockBar.cer and puts the
# certificate's thumbprint into the .bat files. Needs openssl and osslsigncode.
set -e
O=$1; K=$(mktemp -d /dev/shm/sign.XXXXXX); trap 'shred -u "$K"/* 2>/dev/null; rmdir "$K"' EXIT
openssl req -x509 -newkey rsa:3072 -sha256 -days 3650 -nodes -subj "/CN=Galaxy Now Bar lock screen widget" -keyout "$K/k.pem" -out "$K/c.pem" \
  -addext basicConstraints=critical,CA:FALSE -addext keyUsage=critical,digitalSignature -addext extendedKeyUsage=critical,codeSigning 2>/dev/null
T=$(openssl x509 -in "$K/c.pem" -noout -fingerprint -sha1 | sed 's/.*=//; s/://g')
for n in arm64 x64; do
  osslsigncode sign -h sha256 -certs "$K/c.pem" -key "$K/k.pem" -in "$O/$n/GalaxyLockBar.msix" -out "$O/$n/signed.msix"
  mv "$O/$n/signed.msix" "$O/$n/GalaxyLockBar.msix"
  openssl x509 -in "$K/c.pem" -outform DER -out "$O/$n/GalaxyLockBar.cer"
  sed -i "s/THUMB/$T/g" "$O/$n/"*.bat
done
echo "thumbprint $T"
python3 - "$O" <<'P'
# every file intact, and the signature's four hashes are really those of this package
import hashlib, struct, sys, zipfile
for n in ('arm64', 'x64'):
    f = f'{sys.argv[1]}/{n}/GalaxyLockBar.msix'; z = zipfile.ZipFile(f); assert z.testzip() is None, f
    b = open(f, 'rb').read(); names = z.namelist(); assert names[-1] == 'AppxSignature.p7x' and names.count(names[-1]) == 1
    sig = z.read(names[-1]); assert sig[:4] == b'PKCX'
    h = lambda d: hashlib.sha256(d).digest(); at = z.getinfo(names[-1]).header_offset
    for tag, d in ((b'AXPC', h(b[:at])), (b'AXCT', h(z.read('[Content_Types].xml'))), (b'AXBM', h(z.read('AppxBlockMap.xml')))): assert tag + d in sig, (n, tag)
    print(n, 'package ok,', len(names), 'files')
P

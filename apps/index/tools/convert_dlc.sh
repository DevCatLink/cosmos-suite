#!/usr/bin/env bash
# Build-machine tool (x86-64 Linux, not shipped): turn the kit made on the laptop by
#   GalaxyIndex.exe --fetch-converter --accept-qualcomm-licence
# into clip_vision.dlc (int8, for SNPE's Hexagon v66 DSP runtime).
#
#   tools/convert_dlc.sh <staged kit dir> [<work dir>]
#
# Steps: verify the manifest hashes → unpack the QAIRT parts → Python 3.10 venv with the converter's
# dependencies → snpe-onnx-to-dlc (fp32) → calibration list in the DLC's input layout →
# snpe-dlc-quantize (int8) → fp32-DLC vs ONNX Runtime cosine check on the calibration images.
set -euo pipefail
KIT=$(realpath "$1")
WORK=$(realpath -m "${2:-./dlc-work}")
mkdir -p "$WORK"
cd "$WORK"

echo "== verify kit"
python3 -I - "$KIT" <<'EOF'
import hashlib, json, sys, pathlib
kit = pathlib.Path(sys.argv[1]); m = json.loads((kit / "manifest.json").read_text())
for f in m["files"]:
    h = hashlib.sha256((kit / f["file"]).read_bytes()).hexdigest()
    assert h == f["sha256"], f"{f['file']}: sha256 mismatch"
    print("  ok", f["file"])
print("QAIRT", m["qairt_version"], "calibration images:", m["calibration_images"])
EOF

echo "== unpack"
rm -rf sdk && mkdir sdk
for p in "$KIT"/qairt-x86_64-linux-*.tar.gz; do tar -xzf "$p" -C sdk; done
tar -xf "$KIT/calibration.tar" -C "$WORK"
ROOT=$(dirname "$(dirname "$(find sdk -path '*/bin/envsetup.sh' | head -1)")")
echo "SDK root: $ROOT"

echo "== python 3.10 env (the SDK's compiled Python modules target 3.10)"
if [ ! -x venv/bin/python ]; then
  uv venv --python 3.10 venv
  uv pip install --python venv/bin/python "numpy<2" onnx==1.16.1 onnxruntime protobuf pyyaml packaging pandas
fi
# shellcheck disable=SC1091
source venv/bin/activate
export QAIRT_SDK_ROOT="$WORK/$ROOT" SNPE_ROOT="$WORK/$ROOT"
# shellcheck disable=SC1091
source "$QAIRT_SDK_ROOT/bin/envsetup.sh" >/dev/null
export PATH="$QAIRT_SDK_ROOT/bin/x86_64-linux-clang:$PATH" LD_LIBRARY_PATH="$QAIRT_SDK_ROOT/lib/x86_64-linux-clang:${LD_LIBRARY_PATH:-}"

echo "== convert (fp32)"
nice -n 19 snpe-onnx-to-dlc -i "$KIT/vision_model.onnx" -d pixel_values 1,3,224,224 --out_node image_embeds -o clip_vision_fp32.dlc
snpe-dlc-info -i clip_vision_fp32.dlc | tee dlc-info.txt | grep -iE "input|dims" | head -5

echo "== calibration list in the DLC's input layout"
LAYOUT=$(grep -qE "1,224,224,3|1, 224, 224, 3" dlc-info.txt && echo nhwc || echo nchw)
python -I - "$WORK/calibration" "$LAYOUT" <<'EOF'
import sys, pathlib, numpy as np
src = pathlib.Path(sys.argv[1]); layout = sys.argv[2]
out = src.parent / f"calib_{layout}"; out.mkdir(exist_ok=True)
lines = []
for f in sorted(src.glob("calib_*.raw")):
    x = np.fromfile(f, dtype=np.float32).reshape(1, 3, 224, 224)
    if layout == "nhwc": x = x.transpose(0, 2, 3, 1)
    p = out / f.name; np.ascontiguousarray(x).tofile(p); lines.append(str(p))
(out / "input_list.txt").write_text("\n".join(lines) + "\n")
print(layout, len(lines), "inputs")
EOF

echo "== quantize (int8)"
nice -n 19 snpe-dlc-quantize --input_dlc clip_vision_fp32.dlc --input_list "calib_$LAYOUT/input_list.txt" --output_dlc clip_vision.dlc

echo "== check fp32 DLC against ONNX Runtime (CPU) on 8 calibration images"
head -8 "calib_$LAYOUT/input_list.txt" > check_list.txt
rm -rf netrun && snpe-net-run --container clip_vision_fp32.dlc --input_list check_list.txt --output_dir netrun >/dev/null
python -I - "$KIT/vision_model.onnx" "$WORK" "$LAYOUT" <<'EOF'
import sys, pathlib, numpy as np, onnxruntime as ort
model, work, layout = sys.argv[1], pathlib.Path(sys.argv[2]), sys.argv[3]
s = ort.InferenceSession(model, providers=["CPUExecutionProvider"])
files = (work / "check_list.txt").read_text().split()
worst = 1.0
for i, f in enumerate(files):
    x = np.fromfile(f, dtype=np.float32)
    x = x.reshape(1, 224, 224, 3).transpose(0, 3, 1, 2) if layout == "nhwc" else x.reshape(1, 3, 224, 224)
    ref = s.run(["image_embeds"], {"pixel_values": x})[0][0]
    got = np.fromfile(next((work / "netrun" / f"Result_{i}").rglob("*.raw")), dtype=np.float32)[:512]
    c = float(ref @ got / np.linalg.norm(ref) / np.linalg.norm(got)); worst = min(worst, c)
print(f"fp32 DLC vs ONNX: worst cosine {worst:.4f}")
assert worst > 0.99, "conversion is wrong"
EOF
ls -la clip_vision.dlc
echo "done: $WORK/clip_vision.dlc → laptop %LOCALAPPDATA%\\GalaxyStudio\\Index\\models\\npu\\clip_vision.dlc"

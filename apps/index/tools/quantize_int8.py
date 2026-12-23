"""Build-machine tool (not shipped): make the `onnx-int8-cal` pack for Cosmos Index.

    venv/bin/python -I quantize_int8.py <quant kit dir> <out dir>

Input is the kit from `GalaxyIndex.exe --export-quant-kit`: vision_model.onnx (fp32 CLIP ViT-B/32 image
encoder), calibration.tar (the user's Gallery thumbnails as CLIP inputs), manifest.json (SHA-256s).

Mixed precision, because Xenova's all-int8 dynamic model only reached cosine 0.857 vs fp32 on the laptop:
- int8 only for weight matmuls (q/k/v/out projections, MLP fc1/fc2), per-channel weights;
- fp32 kept for the patch-embedding Conv, every LayerNorm piece, softmax, the activation×activation
  attention matmuls (QKᵀ, AV) and the final visual projection.
Two variants are made: dynamic (activations quantized at run time) and static QDQ (activation ranges
calibrated with the percentile method on 3/4 of the thumbnails). Both are scored on the remaining 1/4
(cosine vs fp32 ONNX Runtime); the best variant with worst-case cosine ≥ 0.97 is written as
<out>/vision_model_int8cal.onnx plus pack.json.
"""
import hashlib
import json
import pathlib
import sys
import tarfile
import time

import numpy as np
import onnx
import onnxruntime as ort
from onnxruntime.quantization import (CalibrationDataReader, CalibrationMethod, QuantFormat, QuantType,
                                      quantize_dynamic, quantize_static)
from onnxruntime.quantization.shape_inference import quant_pre_process

TARGET = float(__import__("os").environ.get("GI_TARGET", "0.97"))


def sha256(p):
    h = hashlib.sha256()
    with open(p, "rb") as f:
        for b in iter(lambda: f.read(1 << 22), b""):
            h.update(b)
    return h.hexdigest()


def load_kit(kit):
    m = json.loads((kit / "manifest.json").read_text())
    for f in m["files"]:
        assert sha256(kit / f["file"]) == f["sha256"], f"{f['file']}: sha256 mismatch"
    work = kit / "_unpacked"
    with tarfile.open(kit / "calibration.tar") as t:
        t.extractall(work, filter="data")
    raws = sorted((work / "calibration").glob("calib_*.raw"))
    xs = [np.fromfile(r, dtype=np.float32).reshape(1, 3, 224, 224) for r in raws]
    assert xs, "no calibration images"
    return kit / "vision_model.onnx", xs


def fp32_excludes(model_path):
    """Node names that must stay fp32 (see module doc)."""
    g = onnx.load(model_path, load_external_data=False).graph
    inits = {i.name for i in g.initializer}
    producers = {o: n for n in g.node for o in n.output}
    # constants folded into Constant nodes count as weights too
    consts = {o for n in g.node if n.op_type == "Constant" for o in n.output}
    weights = inits | consts

    def is_weight(name):
        n = producers.get(name)
        # weight may pass through a Transpose/Cast of an initializer
        while n is not None and n.op_type in ("Transpose", "Cast", "Identity") and n.input:
            if n.input[0] in weights:
                return True
            n = producers.get(n.input[0])
        return name in weights

    out = []
    for n in g.node:
        name_l = n.name.lower()
        if n.op_type == "Conv" or "patch_embedding" in name_l:
            out.append(n.name)
        elif n.op_type in ("MatMul", "Gemm") and not any(is_weight(i) for i in n.input):
            out.append(n.name)  # activation × activation (attention scores / context)
        elif "visual_projection" in name_l or "layernorm" in name_l or "layer_norm" in name_l:
            out.append(n.name)
    # the matmul that produces the output embedding (in case it isn't named visual_projection)
    target = next((o.name for o in g.output if o.name == "image_embeds"), g.output[0].name)
    seen, stack = set(), [target]
    while stack:
        t = stack.pop()
        n = producers.get(t)
        if n is None or n.name in seen:
            continue
        seen.add(n.name)
        if n.op_type in ("MatMul", "Gemm"):
            out.append(n.name)
            break
        stack.extend(n.input)
    return sorted(set(out))


class Reader(CalibrationDataReader):
    def __init__(self, xs, name):
        self.it = iter([{name: x} for x in xs])

    def get_next(self):
        return next(self.it, None)


def embeds(path, xs):
    s = ort.InferenceSession(str(path), providers=["CPUExecutionProvider"])
    name = s.get_inputs()[0].name
    out = [o.name for o in s.get_outputs()]
    out = "image_embeds" if "image_embeds" in out else out[0]
    t = time.perf_counter()
    e = np.concatenate([s.run([out], {name: x})[0] for x in xs])
    ms = (time.perf_counter() - t) * 1000 / len(xs)
    return e / np.linalg.norm(e, axis=1, keepdims=True), ms


def main(kit, out):
    kit, out = pathlib.Path(kit), pathlib.Path(out)
    out.mkdir(parents=True, exist_ok=True)
    model, xs = load_kit(kit)
    split = max(1, len(xs) * 3 // 4)
    calib, held = xs[:split], xs[split:] or xs[-8:]
    pre = out / "pre.onnx"
    quant_pre_process(str(model), str(pre), skip_symbolic_shape=True)
    excl = fp32_excludes(pre)
    print(f"{len(xs)} images ({len(calib)} calibration, {len(held)} held out); {len(excl)} nodes kept fp32")
    ref, ref_ms = embeds(model, held)
    print(f"fp32: {ref_ms:.1f} ms/img on this x86 box")
    name = ort.InferenceSession(str(model), providers=["CPUExecutionProvider"]).get_inputs()[0].name
    variants = {}
    dyn = out / "dynamic.onnx"
    quantize_dynamic(str(pre), str(dyn), per_channel=True, weight_type=QuantType.QInt8,
                     op_types_to_quantize=["MatMul", "Gemm"], nodes_to_exclude=excl)
    variants["dynamic"] = dyn
    sta = out / "static_qdq.onnx"
    # Static QDQ needs opset ≥ 13 for per-channel DequantizeLinear; the Xenova export is older, so
    # this variant can fail to load. It is optional: the dynamic one is scored either way.
    quantize_static(str(pre), str(sta), Reader(calib, name), quant_format=QuantFormat.QDQ, per_channel=True,
                    activation_type=QuantType.QUInt8, weight_type=QuantType.QInt8,
                    op_types_to_quantize=["MatMul", "Gemm"], nodes_to_exclude=excl,
                    calibrate_method=CalibrationMethod.Percentile,
                    extra_options={"CalibPercentile": 99.99, "ActivationSymmetric": False, "WeightSymmetric": True})
    variants["static_qdq"] = sta
    scores = {}
    ref_all, _ = embeds(model, xs)
    for k, p in variants.items():
        try:
            e, ms = embeds(p, held)
            e_all, _ = embeds(p, xs)
        except Exception as ex:  # e.g. QDQ per-channel on an opset < 13 model
            print(f"{k}: skipped ({str(ex).splitlines()[0][:160]})")
            continue
        cos = (e * ref).sum(1)
        cos_all = (e_all * ref_all).sum(1)
        scores[k] = {"min_cosine": float(cos.min()), "mean_cosine": float(cos.mean()), "min_cosine_all_images": float(cos_all.min()),
                     "x86_ms": ms, "mb": p.stat().st_size / 1e6}
        print(f"{k}: worst cosine {cos.min():.4f} (held out), {cos_all.min():.4f} (all {len(xs)}), mean {cos.mean():.4f}, {ms:.1f} ms/img (x86), {scores[k]['mb']:.0f} MB")
    ok = [k for k in scores if min(scores[k]["min_cosine"], scores[k]["min_cosine_all_images"]) >= TARGET]
    if not ok:
        sys.exit(f"no variant reached cosine {TARGET}; nothing written")
    best = max(ok, key=lambda k: scores[k]["min_cosine"])
    final = out / "vision_model_int8cal.onnx"
    variants[best].replace(final)
    for p in (pre, dyn, sta):
        p.unlink(missing_ok=True)
    title = ("Image encoder, int8 calibrated on your photos (ONNX Runtime CPU)" if best == "static_qdq"
             else "Image encoder, mixed int8 checked against your photos (ONNX Runtime CPU)")
    pack = {"pack": "onnx-int8-cal", "title": title,
            "licence": "Derived from OpenAI CLIP ViT-B/32 (MIT) via Xenova's ONNX export (MIT).",
            "variant": best, "scores": scores, "fp32_excluded_nodes": len(excl),
            "files": [{"file": final.name, "bytes": final.stat().st_size, "sha256": sha256(final)}],
            "installed": int(time.time())}
    (out / "pack.json").write_text(json.dumps(pack, indent=2))
    print(f"→ {final} ({best}); copy {out}\\* to %LOCALAPPDATA%\\GalaxyStudio\\Index\\models\\onnx-int8-cal\\")


if __name__ == "__main__":
    main(*sys.argv[1:3])

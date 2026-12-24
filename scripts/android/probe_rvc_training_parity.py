#!/usr/bin/env python3
"""Compare local, trusted RVC v2/40k ORT and stock graphs bound to the same weights.

Only numeric metrics are printed; no audio or modified graphs are saved.
"""

import argparse
import math

import numpy as np
import onnx
from onnx import TensorProto, helper
import onnxruntime as ort


def instrument(path, prefix, options):
    model = onnx.load(path, load_external_data=False)
    graph = model.graph
    if any(t.data_location == TensorProto.EXTERNAL for t in graph.initializer):
        raise ValueError("Expected embedded ONNX parameters")
    nodes = {n.name: n for n in graph.node}
    decoder = nodes[prefix + "/dec/conv_pre/Conv"]
    source = nodes[prefix + "/dec/m_source/l_tanh/Tanh"].output[0]
    stem = prefix + "/dec/m_source/l_sin_gen/"
    sine = nodes[stem + "Sin"].output[0]
    prior = nodes[prefix + "/enc_p/proj/Conv"].output[0]
    for probe in (prior, decoder.input[0], sine, source):
        graph.output.append(helper.make_tensor_value_info(probe, TensorProto.FLOAT, None))
    graph.input.extend([
        helper.make_tensor_value_info("parity_use_common_source", TensorProto.BOOL, []),
        helper.make_tensor_value_info("parity_common_source", TensorProto.FLOAT, [1, "samples", 1]),
    ])
    result, random = [], []
    for index, node in enumerate(graph.node):
        for slot, value in enumerate(node.input):
            if value == source:
                node.input[slot] = "parity_selected_source"
        if node.op_type.startswith("Random"):
            if node.op_type not in ("RandomNormalLike", "RandomUniformLike") or not node.name.startswith(stem):
                raise ValueError(f"Unexpected randomness: {node.name}")
            random.append(node.op_type)
            shape = f"parity_random_shape_{index}"
            result.extend([
                helper.make_node("Shape", [node.input[0]], [shape]),
                helper.make_node("ConstantOfShape", [shape], list(node.output),
                                 value=helper.make_tensor("zero", TensorProto.FLOAT, [1], [0])),
            ])
        else:
            result.append(node)
        if source in node.output:
            result.append(helper.make_node(
                "Where", ["parity_use_common_source", "parity_common_source", source], ["parity_selected_source"],
            ))
    if sorted(random) != ["RandomNormalLike", "RandomUniformLike"]:
        raise ValueError(f"Expected two NSF random operators, got {random}")
    del graph.node[:]
    graph.node.extend(result)
    return ort.InferenceSession(model.SerializeToString(), options, providers=["CPUExecutionProvider"])


def metric(reference, actual):
    if reference.shape != actual.shape or not (np.isfinite(reference).all() and np.isfinite(actual).all()):
        raise ValueError("Shape mismatch or non-finite probe result")
    a, b = reference.astype(np.float64), actual.astype(np.float64)
    diff = a - b
    peak = float(np.max(np.abs(diff)))
    signal, error = np.linalg.norm(a), np.linalg.norm(diff)
    snr = math.inf if error == 0 else 20 * math.log10(signal / error) if signal else -math.inf
    return peak, snr


def fixture(frames, variation, speaker):
    rng = np.random.default_rng(frames + variation * 1000)
    f0 = np.full((1, frames), 173., dtype=np.float32)
    if variation:
        f0[:] = np.linspace(95, 390, frames, dtype=np.float32)
    f0[:, frames // 2:3 * frames // 4] = 0
    pitch = np.full((1, frames), 66, dtype=np.int64)
    if variation:
        mel = 1127 * np.log1p(f0 / 700)
        low, high = 1127 * np.log1p(np.array([50, 1100]) / 700)
        pitch = np.rint(np.clip((mel - low) * 254 / (high - low) + 1, 1, 255)).astype(np.int64)
    return {
        "phone": rng.standard_normal((1, frames, 768), dtype=np.float32) * .05,
        "phone_lengths": np.array([frames], dtype=np.int64),
        "pitch": pitch,
        "pitchf": f0,
        "sid": np.array([speaker], dtype=np.int64),
        "rnd": rng.standard_normal((1, 192, frames), dtype=np.float32) * .066666,
        "parity_use_common_source": np.array(False),
        "parity_common_source": np.zeros((1, frames * 400, 1), dtype=np.float32),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("trained")
    parser.add_argument("stock")
    parser.add_argument("--frames", default=[12, 40, 73, 137], nargs="+", type=int)
    parser.add_argument("--sid", default=0, type=int)
    parser.add_argument("--trained-prefix", default="rvc_infer_node/",
                        help="use an empty prefix for the standalone eval branch before ORT merge")
    parser.add_argument("--require-parity", action="store_true",
                        help="fail unless the unmodified source paths meet the waveform gate")
    args = parser.parse_args()
    if any(t < 12 for t in args.frames) or args.sid < 0:
        parser.error("Need at least 12 frames and a nonnegative sid")
    options = ort.SessionOptions()
    options.intra_op_num_threads = 2
    options.inter_op_num_threads = 1
    trained = instrument(args.trained, args.trained_prefix, options)
    stock = instrument(args.stock, "", options)
    failed = []
    for variation in (0, 1):
        for frames in args.frames:
            feeds = fixture(frames, variation, args.sid)
            a, b = trained.run(None, feeds), stock.run(None, feeds)
            expected = (1, 1, frames * 400)
            if a[0].shape != expected or b[0].shape != expected:
                raise ValueError(f"Unexpected audio length at {frames} frames")
            feeds["parity_use_common_source"] = np.array(True)
            feeds["parity_common_source"] = b[-1]
            injected = trained.run([trained.get_outputs()[0].name], feeds)[0]
            pairs = list(zip(("wave", "encoder", "decoder_z", "sin", "source"), a, b, strict=True))
            pairs.append(("common_source_wave", injected, b[0]))
            print(f"frames={frames} variation={variation} sid={args.sid}", flush=True)
            for key, left, right in pairs:
                peak, snr = metric(left, right)
                print(f"  {key:19} peak={peak:.6g} snr_db={snr:.4f}", flush=True)
                if key == "wave" and (peak > 1e-5 or (np.any(left) and snr < 90)):
                    failed.append((frames, variation))
    if args.require_parity and failed:
        raise SystemExit(f"Failed waveform gate (frames, variation): {failed}")


if __name__ == "__main__":
    main()

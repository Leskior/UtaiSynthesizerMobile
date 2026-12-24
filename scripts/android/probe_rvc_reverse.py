#!/usr/bin/env python3
"""Dev proof: known Utai RVC v1/v2 FP32 graphs -> inference PTH, no PyTorch.

Pass an installed, trusted Utai template graph and recipe, not one supplied by
an archive. This is deliberately not a generic ONNX-to-PyTorch converter or a
production parser for untrusted model archives. Optional INDEX uses CPU FAISS.
"""

import argparse
import json
import math
import struct
import zipfile
from pathlib import Path

import numpy as np
import onnx
from onnx import numpy_helper
from onnx.external_data_helper import uses_external_data

SAMPLE_RATE_TAG = {32000: '32k', 40000: '40k', 48000: '48k'}
FEATURE_DIM = {'v1': 256, 'v2': 768}
SLOT_COUNTS = {
    ('v1', 32000): (393, 516), ('v1', 40000): (353, 457), ('v1', 48000): (393, 516),
    ('v2', 32000): (353, 457), ('v2', 40000): (353, 457), ('v2', 48000): (353, 457),
}


def require(ok, message):
    if not ok:
        raise ValueError(message)


def rebuild_weights(source, template, recipe):
    profile = recipe['version'], recipe['sampleRate']
    require((recipe['format'], recipe['f0']) == (1, 1) and profile in SLOT_COUNTS,
            'Only reference v1/v2 f0 templates at 32/40/48 kHz are supported')
    slot_count, tensor_count = SLOT_COUNTS[profile]
    config = list(recipe['config'])
    require(len(config) == 18 and config[17] == recipe['sampleRate']
            and math.prod(config[12]) * 100 == config[17], 'Inconsistent recipe sample rate')
    model = onnx.load(source, load_external_data=False)
    reference = onnx.load(template, load_external_data=False)
    slots = {s['name']: s for s in recipe['initializers']}
    require(len(slots) == slot_count == len(recipe['initializers']), 'Incorrect slot table')
    by_name = {x.name: x for x in model.graph.initializer}
    require(len(by_name) == len(model.graph.initializer) and slots.keys() <= by_name.keys(),
            'Missing or duplicate initializer')
    keep = [x for x in model.graph.initializer if x.name not in slots]
    del model.graph.initializer[:]
    model.graph.initializer.extend(keep)
    require(model.SerializeToString(deterministic=True) == reference.SerializeToString(deterministic=True),
            'ONNX base graph does not match the trusted template')
    weights = {}
    for name, slot in slots.items():
        tensor = by_name[name]
        require(not uses_external_data(tensor) and tensor.data_type == onnx.TensorProto.FLOAT,
                f'{name}: only embedded FP32 weights are supported')
        if slot['speaker_table']:
            require(len(tensor.dims) == 2 and 1 <= tensor.dims[0] <= 1024, 'Invalid embedding table')
            config[15] = tensor.dims[0]
        output_shape = [config[15], slot['dims'][1]] if slot['speaker_table'] else slot['dims']
        require(list(tensor.dims) == output_shape, f'{name}: unexpected ONNX dimensions')
        w = numpy_helper.to_array(tensor)
        require(np.isfinite(w).all(), f'{name}: contains non-finite values')
        if slot['transform'] == 'transpose':
            w = w.T
        else:
            require(slot['transform'] == 'keep', f'{name}: unknown transform')
        keys = slot['source']
        require(not any(k in weights for k in keys), f'{name}: duplicate weight key')
        if len(keys) == 1:
            shape = [config[15], slot['shape'][0][1]] if slot['speaker_table'] else slot['shape'][0]
            require(list(w.shape) == shape, f'{name}: bad PTH shape')
            weights[keys[0]] = w
        else:
            require(len(keys) == 2 and not slot['speaker_table'], f'{name}: unexpected transform')
            g_shape, v_shape = slot['shape']
            require(list(w.shape) == v_shape and g_shape[0] == v_shape[0] and math.prod(g_shape[1:]) == 1,
                    f'{name}: unsupported weight-norm dimensions')
            v = np.ascontiguousarray(w).copy().reshape(v_shape[0], -1)
            norm_input = v.astype(np.float64)
            norms = np.sqrt(np.einsum('ij,ij->i', norm_input, norm_input))
            # A unit basis vector with g=0 represents a zero effective filter
            # without creating 0/0 inside the community loader's weight norm.
            v[norms == 0, 0] = 1
            require(np.all((norms == 0) | ((norms >= 1e-12) & (norms <= 1e12))),
                    f'{name}: pathological weight norm outside proof bounds')
            weights[keys[0]] = norms.astype('<f4').reshape(g_shape)
            weights[keys[1]] = v.reshape(v_shape)
    require(len(weights) == tensor_count, 'Incomplete weight map')
    require(weights['enc_p.emb_phone.weight'].shape[1] == FEATURE_DIM[profile[0]],
            'Feature dimension does not match the RVC version')
    return config, weights


def json_value(v):
    # PyTorch's pickle protocol 2 data subset. Only serializes values computed
    # here; no pickle from an input file is executed or copied to the output.
    if isinstance(v, str):
        s = v.encode('utf-8')
        return b'X' + struct.pack('<I', len(s)) + s
    if type(v) is int:
        return b'J' + struct.pack('<i', v)
    if type(v) is float:
        return b'G' + struct.pack('>d', v)
    if isinstance(v, list):
        return b'](' + b''.join(map(json_value, v)) + b'e' if v else b']'
    if isinstance(v, tuple):
        return b'(' + b''.join(map(json_value, v)) + b't'
    raise ValueError('Unsupported PTH metadata type')


def write_pth(path, version, config, weights):
    meta = bytearray(b'\x80\x02}(' + json_value('weight') + b'}(')
    with zipfile.ZipFile(path, 'x') as archive:
        for ordinal, (key, weight) in enumerate(sorted(weights.items())):
            storage = str(ordinal)
            data = np.ascontiguousarray(weight, dtype='<f4')
            archive.writestr('archive/data/' + storage, memoryview(data).cast('B'))
            item = json_value
            meta += item(key) + b'ctorch._utils\n_rebuild_tensor_v2\n('
            meta += b'(' + item('storage') + b'ctorch\nFloatStorage\n'
            meta += item(storage) + item('cpu') + item(data.size) + b'tQ'
            meta += item(0) + item(data.shape) + item(tuple(x // 4 for x in data.strides))
            meta += b'\x89ccollections\nOrderedDict\n)RtR'
        meta += b'u'
        for key, value in {'config': config, 'version': version, 'f0': 1, 'sr': SAMPLE_RATE_TAG[config[17]],
                           'info': 'Inference weights reconstructed by Utai'}.items():
            meta += json_value(key) + json_value(value)
        archive.writestr('archive/data.pkl', meta + b'u.')
        archive.writestr('archive/version', '3\n')
        archive.writestr('archive/byteorder', 'little')


def read_matrix(npy, dim):
    matrix = np.load(npy, allow_pickle=False, mmap_mode='r')
    require(isinstance(matrix, np.ndarray) and matrix.ndim == 2 and matrix.shape[1] == dim and matrix.shape[0] > 0
            and matrix.dtype.str == '<f4' and matrix.flags.c_contiguous
            and matrix.nbytes <= 128 * 1024 * 1024 and np.isfinite(matrix).all(),
            f'Invalid RVC retrieval matrix: expected {dim} features')
    return matrix


def write_index(matrix, out):
    import faiss

    index = faiss.IndexFlatL2(matrix.shape[1])
    for chunk in range(0, len(matrix), 8192):
        index.add(matrix[chunk:chunk + 8192])
    serialized = faiss.serialize_index(index)
    with out.open('xb') as w:
        w.write(serialized)
    reread = faiss.deserialize_index(np.fromfile(out, dtype='u1'))
    require(reread.ntotal == len(matrix), 'FAISS row count changed')
    for chunk in range(0, len(matrix), 8192):
        n = min(8192, len(matrix) - chunk)
        require(np.array_equal(reread.reconstruct_n(chunk, n).view('<u4'), matrix[chunk:chunk + n].view('<u4')),
                'FAISS changed retrieval vector bits')
    print(f'FAISS FlatL2: {len(matrix)} rows, vectors bit-identical')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ('onnx', 'template', 'recipe', 'out_pth'):
        parser.add_argument(arg, type=Path)
    parser.add_argument('--npy', type=Path)
    parser.add_argument('--out-index', type=Path)
    args = parser.parse_args()
    if bool(args.npy) != bool(args.out_index):
        parser.error('--npy and --out-index must be supplied together')
    recipe = json.loads(args.recipe.read_text('utf-8'))
    config, weights = rebuild_weights(args.onnx, args.template, recipe)
    version = recipe['version']
    matrix = read_matrix(args.npy, FEATURE_DIM[version]) if args.npy else None
    write_pth(args.out_pth, version, config, weights)
    print(f'Wrote {version} {len(weights)} PTH tensors, rate={config[17]}, speaker rows={config[15]}')
    if args.npy:
        write_index(matrix, args.out_index)


if __name__ == '__main__':
    main()

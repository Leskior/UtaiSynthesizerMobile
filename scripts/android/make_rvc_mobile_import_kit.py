#!/usr/bin/env python3
"""Developer-only: make weight-free Utai RVC f0 ONNX + injection plans.

PyTorch is used here, not on Android. Export two synthetic models with different
weights so an unrecognized/folded parameter cannot leak into the graph template.
No community or user weights are inputs to this tool.
"""
import argparse
import hashlib
import json
import sys
from pathlib import Path

import numpy as np
import onnx
import torch
from onnx import numpy_helper

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'converter'))
from architectures.rvc_v2 import SynthesizerTrnMsNSFsidM

ABI = ['phone', 'phone_lengths', 'pitch', 'pitchf', 'sid', 'rnd']


def config(version, sr):
    profile = 'v1' if sr == 40000 else version
    p = ROOT / 'training' / 'assets' / 'configs' / 'rvc' / profile / f'{sr//1000}k.json'
    if not p.is_file():
        # The public Android tree retains the weight-free template recipes, not
        # the desktop training assets. Reuse only their architecture config.
        kit = ROOT / 'src-tauri' / 'android' / 'rvc-import-kit'
        return json.loads((kit / f'{version}-{sr}.json').read_text('utf-8'))['config']
    cfg = json.loads(p.read_text('utf-8'))
    d, m, t = (cfg[k] for k in ('data', 'model', 'train'))
    keys = ('inter_channels', 'hidden_channels', 'filter_channels', 'n_heads', 'n_layers',
            'kernel_size', 'p_dropout', 'resblock', 'resblock_kernel_sizes', 'resblock_dilation_sizes',
            'upsample_rates', 'upsample_initial_channel', 'upsample_kernel_sizes')
    return [d['filter_length']//2+1, t['segment_size']//d['hop_length'], *(m[k] for k in keys), 2, m['gin_channels'], sr]


def sig(a):
    return (a.dtype.str, a.shape, hashlib.sha256(np.ascontiguousarray(a).tobytes()).digest())


def build(version, cfg, path, seed):
    torch.manual_seed(seed)
    net = SynthesizerTrnMsNSFsidM(*cfg, version=version, is_half=False)
    with torch.no_grad():
        for name, p in net.named_parameters():
            p.normal_(0, .025)
            if name.endswith('.weight_g'):
                p.abs_().add_(.35)
    raw = {k: tuple(v.shape) for k, v in net.state_dict().items()}
    net.remove_weight_norm()
    net.eval()
    sources = {}
    for k, p in net.state_dict().items():
        arr = p.numpy()
        variants = [('keep', arr)]
        if arr.ndim == 2 and sig(arr.T) != sig(arr):
            variants.append(('transpose', arr.T))
        for transform, val in variants:
            key = sig(val)
            if key in sources:
                raise ValueError(f'ambiguous synthetic parameter: {k}')
            src = [k + '_g', k + '_v'] if k + '_v' in raw else [k]
            sources[key] = dict(source=src, shape=[raw[x] for x in src], transform=transform,
                                speaker_table=k == 'emb_g.weight')
    channels = 768 if version == 'v2' else 256
    inputs = (torch.zeros(1, 40, channels), torch.tensor([40]), torch.ones(1, 40, dtype=torch.int64),
              torch.full((1, 40), 173., dtype=torch.float32), torch.zeros(1, dtype=torch.int64),
              torch.zeros(1, cfg[2], 40))
    with torch.no_grad():
        torch.onnx.export(net, inputs, str(path), input_names=ABI, output_names=['audio'], opset_version=17,
                          dynamic_axes={'phone': {1:'seq_len'}, 'pitch': {1:'seq_len'}, 'pitchf': {1:'seq_len'},
                                        'rnd': {2:'seq_len'}, 'audio': {2:'audio_len'}},
                          do_constant_folding=False, dynamo=False)
    model = onnx.load(path)
    onnx.checker.check_model(model)
    recipe, constants = {}, []
    for w in model.graph.initializer:
        match = sources.get(sig(numpy_helper.to_array(w)))
        if match is None:
            constants.append(w)
        else:
            recipe[w.name] = dict(**match, dims=list(w.dims))
    used = {k for v in recipe.values() for k in v['source']}
    if used != raw.keys() or len(recipe) < 200:
        raise ValueError(f'parameter coverage mismatch: unused={sorted(raw.keys()-used)}')
    del model.graph.initializer[:]
    model.graph.initializer.extend(constants)
    return model, recipe


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument('out', type=Path)
    ap.add_argument('--profile', action='append', choices=[f'{v}-{s}' for v in ('v1','v2') for s in (32000,40000,48000)])
    opts=ap.parse_args()
    torch.set_num_threads(2)
    opts.out.mkdir(parents=True, exist_ok=False)
    for key in opts.profile or [f'{v}-{s}' for v in ('v1','v2') for s in (32000,40000,48000)]:
        v,s = key.split('-'); sr=int(s)
        cfg=config(v,sr)
        a_path,b_path = (opts.out / f'.{key}.{letter}.onnx' for letter in 'ab')
        a, plan=build(v,cfg,a_path,303)
        b, other=build(v,cfg,b_path,409)
        if plan != other or a.SerializeToString(deterministic=True) != b.SerializeToString(deterministic=True):
            raise ValueError(f'{key}: weighted exports did not reduce to identical templates')
        # Graphs contain deliberate missing initializers until Android binds the plan.
        onnx.save(a, opts.out / f'{key}.graph')
        (opts.out / f'{key}.json').write_text(json.dumps({'version':v, 'sampleRate':sr, 'f0':1, 'config':cfg,
            'format':1, 'initializers':[dict(name=name,**spec) for name,spec in plan.items()]}, separators=(',',':')), 'utf-8')
        a_path.unlink(); b_path.unlink()
        print(f'{key}: {len(plan)} slots, unsigned weights not included', flush=True)


if __name__ == '__main__':
    main()

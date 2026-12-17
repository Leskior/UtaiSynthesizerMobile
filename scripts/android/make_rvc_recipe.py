"""Build weight-free Android RVC recipes from a validated Teto export and calibrated middle graph."""
import argparse
import hashlib
from pathlib import Path

import onnx
from onnx import helper, numpy_helper


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('source', type=Path)
    parser.add_argument('fixed', type=Path)
    parser.add_argument('quantized', type=Path)
    parser.add_argument('destination', type=Path)
    args = parser.parse_args()
    source, fixed, quantized = (onnx.load(p) for p in (args.source, args.fixed, args.quantized))
    actual_hash = hashlib.file_digest(args.source.open('rb'), 'sha256').hexdigest()
    assert actual_hash == '59eb6e16cc0e6a53ecce55ef9cfe6a3bc769ad8d5cd752656eb84ebf3e5ac3f7'
    dest = args.destination
    dest.mkdir(parents=True, exist_ok=True)
    g = source.graph
    metadata = {x.name: x for x in [*fixed.graph.input, *fixed.graph.output, *fixed.graph.value_info]}
    originals = {x.name: x for x in g.initializer}
    init = originals | {x.name: x for x in quantized.graph.initializer if x.name not in originals}
    nodes = list(g.node)
    pos = {n.name: i for i, n in enumerate(nodes)}
    first = pos['/dec/ups.1/ConvTranspose']
    last = pos['/dec/Div_1'] + 1
    hot = pos['/dec/resblocks.5/convs1.0/Conv']
    after_hot = pos['/dec/resblocks.5/Add_2'] + 1
    assert isinstance(metadata['audio'].type.tensor_type.shape.dim[-1].dim_value, int)

    def names_in(ns):
        return {v for n in ns for v in n.input if v}

    def names_out(ns):
        return {v for n in ns for v in n.output if v}

    def sort(ns):
        pending = list(ns)
        ready = names_in(ns) - names_out(ns)
        ordered = []
        while pending:
            layer = [n for n in pending if all(not x or x in ready for x in n.input)]
            assert layer, 'cycle in recipe'
            ids = {n.name for n in layer}
            pending = [n for n in pending if n.name not in ids]
            ordered.extend(layer)
            ready.update(names_out(layer))
        return ordered

    def emit(name, ns, ins, outs, use_override=False):
        names = (names_in(ns) - names_out(ns)) & init.keys()
        referenced = []
        small = []
        for key in sorted(names):
            if key in originals or key.endswith(('.weight_quantized', '.bias_quantized')):
                referenced.append(key)
            else:
                small.append(init[key])
        shapes = {v.name: v for v in g.input}
        for x in set(ins + outs) - shapes.keys():
            value = onnx.ValueInfoProto()
            value.CopyFrom(metadata[x])
            dims = value.type.tensor_type.shape.dim
            dim = dims[-1]
            assert len(dims) == 3 and dim.dim_value % 500 == 0, (x, value)
            dim.dim_param = 'utai_time_' + str(dim.dim_value // 500) if use_override else 'utai_dynamic_' + x.split('/')[-1]
            shapes[x] = value
        model = onnx.ModelProto()
        model.CopyFrom(source)
        model.graph.CopyFrom(helper.make_graph(ns, name, [shapes[i] for i in ins], [shapes[o] for o in outs], small))
        (dest / f'{name}.bin').write_bytes(model.SerializeToString())
        (dest / f'{name}.txt').write_text(''.join(x + '\n' for x in referenced), encoding='utf-8')

    def split_layout(prefix, start, stop, middle, suffix):
        p = nodes[:start]
        tail = nodes[stop:]
        names = [x.name for x in g.input]
        final = [x.name for x in g.output]
        middle_in = sorted(names_in(middle) - names_out(middle) - init.keys())
        tail_in = sorted(names_in(tail) - names_out(tail) - init.keys())
        p_out = sorted(names_out(p) & set(middle_in + tail_in))
        middle_out = sorted(names_out(middle) & set(tail_in))
        emit(f'{prefix}-prefix', p, names, p_out)
        emit(f'{prefix}-suffix', tail, tail_in, final)
        emit(suffix, middle, middle_in, middle_out, True)

    split_layout('stage', first, last, nodes[first:last], 'stage-fp32')
    qnodes = list(quantized.graph.node)
    shape0 = [x.name for x in quantized.graph.input]
    shape1 = [x.name for x in quantized.graph.output]
    emit('stage-int8', qnodes, sorted(shape0), sorted(shape1), True)
    # Keep the rest of the upsampling stage dynamic when only INT8 is enabled.
    graph = helper.make_graph(qnodes, 'quantized', list(quantized.graph.input), list(quantized.graph.output), list(quantized.graph.initializer))
    clone = onnx.ModelProto()
    clone.CopyFrom(quantized)
    clone.graph.CopyFrom(graph)
    clone = onnx.shape_inference.infer_shapes(clone)
    block_out = nodes[after_hot - 1].output[0]
    block_input = '/dec/Add_4_output_0'
    pre = nodes[:hot]
    by_output = {o: n for n in qnodes for o in n.output}
    prefix_outputs = names_out(pre)
    needed = {}
    def visit(name):
        if name in prefix_outputs or (name in init and name not in by_output):
            return
        n = by_output[name]
        if n.name in needed:
            return
        needed[n.name] = n
        for value in n.input:
            if value:
                visit(value)
    visit(block_out)
    extracted = sort(list(needed.values()))
    assert sum(n.op_type == 'Conv' for n in extracted) == 6
    assert block_input in names_in(extracted)
    split_layout('block', hot, after_hot, extracted, 'block-int8')


if __name__ == '__main__':
    main()

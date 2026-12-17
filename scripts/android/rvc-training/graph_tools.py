"""Build ORT training graphs with a public waveform gradient alongside trainable parameters."""
import copy
from pathlib import Path

import onnx
import numpy as np
import onnxruntime as ort
from onnxruntime.capi._pybind_state import GradientGraphBuilder, get_optimized_model
from onnxruntime.training import artifacts
from onnxruntime.training import onnxblock
from onnxruntime.training.onnxblock import _training_graph_utils as train_utils


def rewrite_layer_normalization(model):
    """Expand opset-17 LayerNormalization nodes into differentiable primitive ops.

    ORT's gradient builder for LayerNormalization asks for output slots Mean and
    InvStd. PyTorch's opset-17 export may serialize only Y, which causes the old
    OutputDefs bounds assertion while making the trainable RVC Prior graph.
    """
    # PyTorch's legacy exporter often omits ValueInfo for internal activations.
    # Infer shapes first so LayerNorm rank/axis expansion does not depend on that
    # exporter detail.
    try:
        model = onnx.shape_inference.infer_shapes(model)
    except Exception:
        # Preserve the original error context from shape_of below if inference
        # cannot handle an operator in this training graph.
        pass
    infos = {v.name: v for v in list(model.graph.input) + list(model.graph.value_info) + list(model.graph.output)}
    initializers = {v.name: v for v in model.graph.initializer}

    def shape_of(name):
        if name in initializers:
            return list(initializers[name].dims)
        value = infos.get(name)
        if value is None or not value.type.HasField('tensor_type'):
            raise RuntimeError(f'Cannot determine tensor rank for LayerNormalization input {name}')
        return list(value.type.tensor_type.shape.dim)

    rewritten = []
    serial = 0
    for node in model.graph.node:
        if node.op_type != 'LayerNormalization' or node.domain not in ('', 'ai.onnx'):
            rewritten.append(node)
            continue
        serial += 1
        attrs = {a.name: onnx.helper.get_attribute_value(a) for a in node.attribute}
        x, scale = node.input[:2]
        bias = node.input[2] if len(node.input) > 2 else ''
        output = node.output[0]
        rank = len(shape_of(x))
        axis = int(attrs.get('axis', -1))
        axis = axis + rank if axis < 0 else axis
        eps_name = f'utai_ln_eps_{serial}'
        one_name = f'utai_ln_one_{serial}'
        mean_name = node.output[1] if len(node.output) > 1 and node.output[1] else f'utai_ln_mean_{serial}'
        inv_name = node.output[2] if len(node.output) > 2 and node.output[2] else f'utai_ln_invstd_{serial}'
        centered = f'utai_ln_centered_{serial}'
        square = f'utai_ln_square_{serial}'
        variance = f'utai_ln_variance_{serial}'
        variance_eps = f'utai_ln_variance_eps_{serial}'
        std = f'utai_ln_std_{serial}'
        normalized = f'utai_ln_normalized_{serial}'
        scaled = f'utai_ln_scaled_{serial}'
        model.graph.initializer.extend([
            onnx.numpy_helper.from_array(np.asarray(attrs.get('epsilon', 1e-5), dtype=np.float32), eps_name),
            onnx.numpy_helper.from_array(np.asarray(1.0, dtype=np.float32), one_name),
        ])
        axes = list(range(axis, rank))
        rewritten.extend([
            # ReduceMean axes are an attribute in the model's opset 17 graph.
            onnx.helper.make_node('ReduceMean', [x], [mean_name], axes=axes, keepdims=1),
            onnx.helper.make_node('Sub', [x, mean_name], [centered]),
            onnx.helper.make_node('Mul', [centered, centered], [square]),
            onnx.helper.make_node('ReduceMean', [square], [variance], axes=axes, keepdims=1),
            onnx.helper.make_node('Add', [variance, eps_name], [variance_eps]),
            onnx.helper.make_node('Sqrt', [variance_eps], [std]),
            onnx.helper.make_node('Div', [one_name, std], [inv_name]),
            onnx.helper.make_node('Mul', [centered, inv_name], [normalized]),
            onnx.helper.make_node('Mul', [normalized, scale], [scaled]),
        ])
        if bias:
            rewritten.append(onnx.helper.make_node('Add', [scaled, bias], [output]))
        else:
            rewritten.append(onnx.helper.make_node('Identity', [scaled], [output]))
        # Preserve optional outputs consumed elsewhere, if the source graph exposes them.
        for slot, output_name in ((1, mean_name), (2, inv_name)):
            if len(node.output) > slot and node.output[slot] and node.output[slot] != output_name:
                rewritten.append(onnx.helper.make_node('Identity', [output_name], [node.output[slot]]))
    del model.graph.node[:]
    model.graph.node.extend(rewritten)
    return model


def make_pytorch_adamw():
    """Desktop RVC 40k settings, not ORT onnxblock's generic AdamW defaults."""
    return onnxblock.optim.AdamW(betas=(0.8, 0.99), eps=1e-9, weight_decay=0.01)


def enforce_pytorch_adam_mode(path):
    model = onnx.load(path)
    nodes = [n for n in model.graph.node if n.domain == 'com.microsoft' and n.op_type == 'AdamWOptimizer']
    if len(nodes) != 1:
        raise RuntimeError(f'Expected one com.microsoft::AdamWOptimizer, found {len(nodes)}')
    node = nodes[0]
    found = False
    for attr in node.attribute:
        if attr.name == 'adam_mode':
            attr.i = 0  # ORT AdamMode::Default == PyTorch AdamW update convention.
            found = True
    if not found:
        node.attribute.append(onnx.helper.make_attribute('adam_mode', 0))
    onnx.save(model, path)


def make_artifacts(model, trainable, out, exposed_gradients=()):
    out = Path(out)
    out.mkdir(parents=True, exist_ok=True)
    trainable = set(trainable)
    exposed_gradients = set(exposed_gradients)
    assert trainable and not trainable.intersection(exposed_gradients)
    # Expand LayerNorm before ORT's automatic gradient builder; then make the optimizer
    # match the desktop 40k RVC config and PyTorch's AdamW mode.
    forward = rewrite_layer_normalization(copy.deepcopy(model))
    artifacts.generate_artifacts(forward, requires_grad=sorted(trainable),
                                 optimizer=make_pytorch_adamw(), artifact_directory=out)
    enforce_pytorch_adam_mode(out / 'optimizer_model.onnx')
    if not exposed_gradients:
        return
    forward = rewrite_layer_normalization(copy.deepcopy(model))
    train_utils._move_initializers_to_inputs(forward, trainable)
    names = [value.name for value in forward.graph.output]
    opts = ort.SessionOptions()
    opts.log_severity_level = 3
    requires_grad = trainable | exposed_gradients
    optimized = get_optimized_model(forward.SerializeToString(), requires_grad, opts)
    builder = GradientGraphBuilder(optimized, {names[0]}, requires_grad, names[0], opts)
    builder.build()
    gradients = onnx.load_from_string(builder.get_model())
    named_outputs = {value.name: value for value in gradients.graph.output}
    ordered = names + [f'{name}_grad' for name in sorted(exposed_gradients)] + [
        f'{value.name}_grad' for value in gradients.graph.input if value.name in trainable]
    del gradients.graph.output[:]
    gradients.graph.output.extend(named_outputs[name] for name in ordered)
    train_utils.build_gradient_accumulation_graph(gradients, trainable)
    for name in sorted(exposed_gradients):
        value = next(x for x in gradients.graph.output if x.name == f'{name}_grad')
        public = f'vjp_{name}'
        gradients.graph.node.append(onnx.helper.make_node('Identity', [value.name], [public]))
        value.name = public
    onnx.save(gradients, out / 'training_model.onnx')

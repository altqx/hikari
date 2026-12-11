/// One input port read by a `math.calculate` operation, with its Node panel display label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OperationInput {
    pub port: &'static str,
    pub label: &'static str,
}

/// Metadata for one `math.calculate` operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Operation {
    pub name: &'static str,
    pub inputs: &'static [OperationInput],
    pub eased: bool,
}

const TWO: &[OperationInput] = &[
    OperationInput {
        port: "a",
        label: "a",
    },
    OperationInput {
        port: "b",
        label: "b",
    },
];
const ONE: &[OperationInput] = &[OperationInput {
    port: "a",
    label: "a",
}];
const CLAMP: &[OperationInput] = &[
    OperationInput {
        port: "a",
        label: "value",
    },
    OperationInput {
        port: "b",
        label: "low",
    },
    OperationInput {
        port: "c",
        label: "high",
    },
];
const LERP: &[OperationInput] = &[
    OperationInput {
        port: "a",
        label: "a",
    },
    OperationInput {
        port: "b",
        label: "b",
    },
    OperationInput {
        port: "c",
        label: "t",
    },
];
const MAP_RANGE: &[OperationInput] = &[
    OperationInput {
        port: "a",
        label: "value",
    },
    OperationInput {
        port: "b",
        label: "from low",
    },
    OperationInput {
        port: "c",
        label: "from high",
    },
    OperationInput {
        port: "d",
        label: "to low",
    },
    OperationInput {
        port: "e",
        label: "to high",
    },
];
const SNAP: &[OperationInput] = &[
    OperationInput {
        port: "a",
        label: "value",
    },
    OperationInput {
        port: "b",
        label: "step",
    },
];
const ATAN2: &[OperationInput] = &[
    OperationInput {
        port: "a",
        label: "y",
    },
    OperationInput {
        port: "b",
        label: "x",
    },
];
const POINTS: &[OperationInput] = &[
    OperationInput {
        port: "p",
        label: "from",
    },
    OperationInput {
        port: "q",
        label: "to",
    },
];
const WAVE: &[OperationInput] = &[
    OperationInput {
        port: "a",
        label: "phase",
    },
    OperationInput {
        port: "b",
        label: "low",
    },
    OperationInput {
        port: "c",
        label: "high",
    },
];
const EASE: &[OperationInput] = &[OperationInput {
    port: "a",
    label: "t",
}];

const fn op(name: &'static str, inputs: &'static [OperationInput], eased: bool) -> Operation {
    Operation {
        name,
        inputs,
        eased,
    }
}

const OPERATIONS: [Operation; 33] = [
    op("add", TWO, false),
    op("subtract", TWO, false),
    op("multiply", TWO, false),
    op("divide", TWO, false),
    op("modulo", TWO, false),
    op("power", TWO, false),
    op("minimum", TWO, false),
    op("maximum", TWO, false),
    op("floor", ONE, false),
    op("ceil", ONE, false),
    op("round", ONE, false),
    op("absolute", ONE, false),
    op("negate", ONE, false),
    op("sine", ONE, false),
    op("cosine", ONE, false),
    op("clamp", CLAMP, false),
    op("lerp", LERP, false),
    op("map_range", MAP_RANGE, false),
    op("snap", SNAP, false),
    op("sign", ONE, false),
    op("fraction", ONE, false),
    op("square_root", ONE, false),
    op("log", ONE, false),
    op("exp", ONE, false),
    op("tangent", ONE, false),
    op("atan2", ATAN2, false),
    op("distance", POINTS, false),
    op("angle", POINTS, false),
    op("wave_sine", WAVE, false),
    op("wave_triangle", WAVE, false),
    op("wave_square", WAVE, false),
    op("wave_saw", WAVE, false),
    op("ease", EASE, true),
];

/// Returns all 33 built-in `math.calculate` operations in catalogue order.
pub fn operations() -> &'static [Operation] {
    &OPERATIONS
}

/// Looks up one `math.calculate` operation by name.
pub fn operation(name: &str) -> Option<&'static Operation> {
    OPERATIONS.iter().find(|o| o.name == name)
}

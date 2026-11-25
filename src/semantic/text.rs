use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum Operation {
    Validate(Option<usize>),
    Bytes,
    Length,
    Copy { terminated: bool },
    View,
    CBytes,
    CPointer,
    Release,
    Equals,
    ParseI64,
    ParseU64,
    IsAscii,
    StartsWith,
    EndsWith,
    Find,
    FindByte,
    CopyHeap { terminated: bool },
    CStringInto(Option<usize>),
    SmallCopy(usize),
    SmallCPointer,
    SmallCBytes,
    SmallRelease,
}

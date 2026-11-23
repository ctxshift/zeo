"""Call the fixed bridge WIT interface through wasmtime-py's pinned C bindings."""

import ctypes

from wasmtime import _ffi as ffi
from wasmtime import component
from wasmtime.component._enter import enter_wasm

from wasi_net_host import WasiNetHost


Value = ffi.wasmtime_component_val_t
S32 = ffi.WASMTIME_COMPONENT_S32.value
U16 = ffi.WASMTIME_COMPONENT_U16.value
U32 = ffi.WASMTIME_COMPONENT_U32.value
BOOL = ffi.WASMTIME_COMPONENT_BOOL.value
LIST = ffi.WASMTIME_COMPONENT_LIST.value
U8 = ffi.WASMTIME_COMPONENT_U8.value

# Parameter types follow adapter/wit/bridge.wit. Wasmtime also checks them
# against the actual component during every call.
SIGNATURES = {
    "open": (),
    "bind": (S32, U16),
    "listen": (S32, U32),
    "accept": (S32,),
    "poll": (S32, BOOL, U32),
    "recv": (S32, U32),
    "send": (S32, LIST),
    "close": (S32,),
    "wait": (LIST, U32),
}
FIELDS = {S32: "s32", U32: "u32", U16: "u16", BOOL: "boolean"}
STRIDE = ctypes.sizeof(Value)
TAG_OFFSET = Value.kind.offset
BYTE_OFFSET = Value.of.offset + ffi.wasmtime_component_valunion_t.u8.offset


def byte_arguments(data):
    # The C API models a WIT list as an array of tagged values. Assign both
    # columns in bulk to avoid constructing a Python object for each byte.
    values = (Value * len(data))()
    raw = memoryview(values).cast("B")
    raw[TAG_OFFSET::STRIDE] = bytes([U8]) * len(data)
    raw[BYTE_OFFSET::STRIDE] = data
    return values


def receive_result(value, max_size):
    if value.kind != ffi.WASMTIME_COMPONENT_RESULT.value or not value.of.result.val:
        raise ValueError("invalid WASI receive result")
    payload = value.of.result.val.contents
    if not value.of.result.is_ok:
        if payload.kind != S32:
            raise ValueError("invalid WASI receive error")
        return payload.of.s32
    if payload.kind != LIST or payload.of.list.size > max_size:
        raise ValueError("invalid WASI receive buffer")
    size = payload.of.list.size
    if not size:
        return b""
    # The result owns this array until wasmtime_component_val_delete. Copy
    # its byte column before that call, using the generated C layout.
    raw = (ctypes.c_ubyte * (size * STRIDE)).from_address(
        ctypes.addressof(payload.of.list.data.contents)
    )
    return memoryview(raw).cast("B")[BYTE_OFFSET::STRIDE].tobytes()


class BulkWasiNetHost(WasiNetHost):
    def __init__(self, port, engine=None, should_stop=None):
        super().__init__(port, engine, should_stop=should_stop)
        try:
            # The bulk decoder reads the byte column directly. Check the element
            # type once before accepting traffic, even for an empty first read.
            result = self.functions["recv"].type(self.store).result
            if not isinstance(result, component.ResultType):
                raise TypeError("net-recv must return a result")
            ok = result.ok
            if not (
                isinstance(ok, component.ListType)
                and isinstance(ok.element, component.U8)
                and isinstance(result.err, component.S32)
            ):
                raise TypeError("net-recv must return result<list<u8>, s32>")
        except BaseException:
            self.close()
            raise

    def call(self, name, *args):
        signature = SIGNATURES[name]
        params = (Value * len(signature))()
        for param, kind, arg in zip(params, signature, args, strict=True):
            param.kind = kind
            if kind == LIST:
                values = byte_arguments(arg)
                param.of.list.size = len(values)
                param.of.list.data = values
            else:
                setattr(param.of, FIELDS[kind], arg)

        # Parameters borrow Python-owned buffers for the synchronous call.
        # The C API returns owned values; delete only those, including nested
        # allocations in result<list<u8>, s32>.
        function = self.functions[name]
        result = Value()
        returns_value = name != "close"
        enter_wasm(
            lambda: ffi.wasmtime_component_func_call(
                ctypes.byref(function._func),
                self.store._context(),
                params,
                len(params),
                ctypes.byref(result) if returns_value else None,
                int(returns_value),
            )
        )
        try:
            if name == "recv":
                return receive_result(result, args[1])
            if returns_value:
                if result.kind != S32:
                    raise ValueError(f"invalid result for net-{name}")
                return result.of.s32
            return None
        finally:
            if returns_value:
                ffi.wasmtime_component_val_delete(ctypes.byref(result))
            function.post_return(self.store)

let compiler;

self.addEventListener("message", async ({ data: source }) => {
    if (!compiler) {
        try {
            const bindings = await import("./playground-assets/compiler.js");
            await bindings.default();
            compiler = bindings.compile;
            self.postMessage({ kind: "ready" });
        } catch (error) {
            self.postMessage({ kind: "load-error", detail: String(error) });
            return;
        }
    }

    let bytes;
    try {
        bytes = compiler(source);
    } catch (error) {
        const kind = typeof error === "string" ? "diagnostics" : "compiler-error";
        self.postMessage({ kind, detail: String(error) });
        return;
    }

    self.postMessage({ kind: "running" });
    try {
        const module = await WebAssembly.compile(bytes);
        if (WebAssembly.Module.imports(module).length !== 0) {
            throw new Error("Playground programs must have no WebAssembly imports.");
        }
        const instance = await WebAssembly.instantiate(module, {});
        const value = instance.exports.run();
        self.postMessage({ kind: "result", value, bytes: bytes.length });
    } catch (error) {
        self.postMessage({ kind: "trap", detail: String(error) });
    }
});

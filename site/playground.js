import { examples } from "./playground-examples.mjs";
import { enableHighlighting } from "./playground-highlight.js";

const form = document.querySelector("#playground-form");
const source = document.querySelector("#source");
const run = document.querySelector("#run");
const cancel = document.querySelector("#cancel");
const status = document.querySelector("#status");
const output = document.querySelector("#output");

const LOAD_TIMEOUT_MS = 20_000;
const RUN_TIMEOUT_MS = 2_000;
const encoder = new TextEncoder();
let worker;
let timer;
let ready = false;

const picker = document.querySelector("#example");
const drafts = new Map();
let selected = 0;
for (const example of examples) picker.add(new Option(example.title));
picker.addEventListener("change", () => {
    drafts.set(selected, source.value);
    selected = picker.selectedIndex;
    source.value = drafts.get(selected) ?? examples[selected - 1].source;
    source.scrollTop = source.scrollLeft = 0;
    source.dispatchEvent(new Event("input"));
    finish("Ready to run.");
});
enableHighlighting(source, document.querySelector("#highlight")).catch(console.error);

function setBusy(busy) {
    picker.disabled = busy;
    run.disabled = busy;
    cancel.disabled = !busy;
}

function finish(message, detail = "") {
    clearTimeout(timer);
    setBusy(false);
    status.textContent = message;
    output.textContent = detail;
    output.hidden = detail === "";
}

function stop(message, detail) {
    worker?.terminate();
    worker = undefined;
    ready = false;
    finish(message, detail);
}

function allowRunTime() {
    clearTimeout(timer);
    timer = setTimeout(() => stop("Timed out.", "Compilation and execution have a two-second limit."), RUN_TIMEOUT_MS);
}

function startWorker() {
    const active = new Worker(new URL("./playground-worker.js", import.meta.url), { type: "module" });
    active.addEventListener("message", ({ data }) => {
        if (active !== worker) return;
        switch (data.kind) {
            case "ready":
                ready = true;
                status.textContent = "Compiling…";
                allowRunTime();
                break;
            case "running":
                status.textContent = "Running…";
                break;
            case "result":
                finish(`Compiled · ${data.bytes} bytes of WebAssembly`, `> run()\n← ${data.value}`);
                break;
            case "diagnostics":
                finish("Compilation failed.", data.detail);
                break;
            case "trap":
                finish("Program trapped.", data.detail);
                break;
            case "compiler-error":
                stop("Compiler stopped.", data.detail);
                break;
            case "load-error":
                stop("Could not load the compiler.", data.detail);
                break;
        }
    });
    active.addEventListener("error", () => {
        if (active === worker) stop("Could not start the playground worker.");
    });
    return active;
}

form.addEventListener("submit", (event) => {
    event.preventDefault();
    if (run.disabled) return;
    const bytes = encoder.encode(source.value);
    if (bytes.length > source.maxLength) {
        finish("Source exceeds the 16 KiB limit.");
        return;
    }

    setBusy(true);
    output.hidden = true;
    status.textContent = ready ? "Compiling…" : "Loading compiler…";
    try {
        worker ??= startWorker();
        worker.postMessage(source.value);
        if (ready) {
            allowRunTime();
        } else {
            timer = setTimeout(() => stop("Loading the compiler timed out."), LOAD_TIMEOUT_MS);
        }
    } catch (error) {
        stop("Could not start the playground worker.", error.message);
    }
});

cancel.addEventListener("click", () => stop("Canceled."));
setBusy(false);

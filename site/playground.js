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

const tabWasm = document.querySelector("#tab-wasm");
const tabVm = document.querySelector("#tab-vm");
const wasmPanel = document.querySelector("#wasm-panel");
const vmPanel = document.querySelector("#vm-panel");
const vmLaunch = document.querySelector("#vm-launch");
const vmStorage = document.querySelector("#vm-storage");
const vmPopout = document.querySelector("#vm-popout");
const vmStatus = document.querySelector("#vm-status");
const vmFrameWrap = document.querySelector("#vm-frame-wrap");

let manifestChecked = false;

function buildVmUrl() {
    const params = new URLSearchParams({ distro: "desktop", open: "lite-xl" });
    if (vmStorage?.value === "temporary") {
        params.set("data", "temporary");
    }
    return `/playground/vm/?${params.toString()}`;
}

function syncVmLinks() {
    if (vmPopout) {
        vmPopout.href = buildVmUrl();
    }
}

async function checkVmManifest() {
    if (manifestChecked || !vmStatus) return;
    manifestChecked = true;
    try {
        const res = await fetch("/playground/vm/manifest.json", { cache: "no-store" });
        if (!res.ok) {
            vmStatus.textContent = "Playground VM image is not uploaded yet (manifest unavailable).";
            return;
        }
        const manifest = await res.json();
        const mib = manifest.totalBytes ? (manifest.totalBytes / (1024 * 1024)).toFixed(0) : "?";
        const ver = manifest.zeoVersion || "0.3.1";
        if (!vmFrameWrap?.firstElementChild) {
            vmStatus.textContent = `Ready · Zeo ${ver} desktop image (${mib} MiB download on launch).`;
        }
    } catch {
        manifestChecked = false;
    }
}

function setMode(mode) {
    const desktop = mode === "desktop";
    tabWasm?.classList.toggle("is-active", !desktop);
    tabVm?.classList.toggle("is-active", desktop);
    tabWasm?.setAttribute("aria-selected", String(!desktop));
    tabVm?.setAttribute("aria-selected", String(desktop));
    if (wasmPanel) wasmPanel.hidden = desktop;
    if (vmPanel) vmPanel.hidden = !desktop;
    if (desktop) {
        syncVmLinks();
        void checkVmManifest();
    }
}

tabWasm?.addEventListener("click", () => setMode("wasm"));
tabVm?.addEventListener("click", () => setMode("desktop"));
vmStorage?.addEventListener("change", syncVmLinks);

vmLaunch?.addEventListener("click", () => {
    if (!window.crossOriginIsolated) {
        if (vmStatus) {
            vmStatus.textContent =
                "Browser cross-origin isolation (COOP/COEP) is required for SharedArrayBuffer. Reload over https://zeolang.com/playground.";
        }
        return;
    }
    const url = buildVmUrl();
    syncVmLinks();
    if (vmLaunch) vmLaunch.textContent = "Reload Desktop";
    if (vmStatus) vmStatus.textContent = "Booting Zeo Linux Desktop (Lite XL + Zeo 0.3.1)…";
    const frame = document.createElement("iframe");
    frame.className = "vm-frame";
    frame.title = "Zeo Linux Desktop Playground";
    frame.setAttribute("allow", "cross-origin-isolated; clipboard-read; clipboard-write");
    frame.src = url;
    frame.addEventListener("load", () => {
        if (vmStatus) {
            vmStatus.textContent = "Desktop VM loaded · open Lite XL or Zeo Terminal inside the desktop.";
        }
    });
    if (vmFrameWrap) {
        vmFrameWrap.hidden = false;
        vmFrameWrap.replaceChildren(frame);
    }
});

if (new URLSearchParams(window.location.search).get("mode") === "desktop") {
    setMode("desktop");
}

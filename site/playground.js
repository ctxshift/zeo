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
const vmBackWasm = document.querySelector("#vm-back-wasm");
const wasmPanel = document.querySelector("#wasm-panel");
const vmPanel = document.querySelector("#vm-panel");
const vmLaunch = document.querySelector("#vm-launch");
const vmStorage = document.querySelector("#vm-storage");
const vmOpen = document.querySelector("#vm-open");
const vmPopout = document.querySelector("#vm-popout");
const vmStatus = document.querySelector("#vm-status");
const vmFrameWrap = document.querySelector("#vm-frame-wrap");

let manifestChecked = false;
const initialSearch = new URLSearchParams(window.location.search);

const safeExample = (() => {
    const raw = initialSearch.get("example");
    return raw && /^[a-zA-Z0-9_-]+$/.test(raw) ? raw : null;
})();
const customDataDisk = (() => {
    const d = initialSearch.get("data");
    return d && /^[a-zA-Z0-9_-]{1,32}$/.test(d) ? d : null;
})();
const initialStorageParam = initialSearch.get("storage");
const initialSafe = initialSearch.get("safe") === "1" || initialSearch.get("safe") === "true";
const initialJit = initialSearch.get("jit");
const initialLaunch = initialSearch.get("launch");

if (vmStorage && (initialSafe || initialStorageParam === "tmpfs" || initialStorageParam === "temporary" || customDataDisk === "temporary")) {
    vmStorage.value = "temporary";
}
if (vmOpen) {
    const openParam = initialSearch.get("open") ?? initialLaunch ?? "";
    if (["lite-xl", "files", "pcmanfm", "workspace"].includes(openParam)) {
        vmOpen.value = openParam === "pcmanfm" ? "files" : openParam;
    }
}

function buildVmUrl() {
    const params = new URLSearchParams({ distro: "desktop" });
    if (vmStorage?.value === "temporary") {
        params.set("data", "temporary");
    } else if (customDataDisk && customDataDisk !== "temporary") {
        params.set("data", customDataDisk);
    }
    const openVal = vmOpen?.value || "";
    if (openVal) {
        params.set("open", openVal);
    }
    if (initialJit === "0" || initialJit === "1") {
        params.set("jit", initialJit);
    }
    if (initialLaunch && initialLaunch !== openVal) {
        params.set("launch", initialLaunch);
    }
    if (safeExample) {
        params.set("example", safeExample);
    }
    return `/playground/vm/?${params.toString()}`;
}

function syncBrowserUrl(mode) {
    try {
        const next = new URL(window.location.href);
        if (mode === "desktop") {
            next.searchParams.set("mode", "desktop");
            if (vmStorage?.value === "temporary") {
                next.searchParams.set("storage", "tmpfs");
            } else {
                next.searchParams.delete("storage");
            }
            const openVal = vmOpen?.value || "";
            if (openVal) next.searchParams.set("open", openVal);
            else next.searchParams.delete("open");
        } else {
            next.searchParams.delete("mode");
            next.searchParams.delete("storage");
            next.searchParams.delete("open");
        }
        window.history.replaceState(null, "", next.toString());
    } catch {
        // Ignore history restrictions in synthetic contexts.
    }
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
            vmStatus.textContent = "VM manifest unavailable (not uploaded yet)";
            return;
        }
        const manifest = await res.json();
        const mib = manifest.totalBytes ? (manifest.totalBytes / (1024 * 1024)).toFixed(0) : "?";
        const ver = manifest.zeoVersion || "0.3.2";
        if (vmFrameWrap?.dataset.loaded !== "1") {
            vmStatus.textContent = `Zeo ${ver} · ${mib} MiB · Booting…`;
        } else {
            vmStatus.textContent = `Zeo ${ver} · Ready`;
        }
    } catch {
        manifestChecked = false;
    }
}

let vmLaunchSeq = 0;

function teardownDesktopVm(noticeHtml = "") {
    if (!vmFrameWrap) return false;
    const existing = vmFrameWrap.querySelector("iframe");
    if (existing) {
        try {
            existing.src = "about:blank";
        } catch {
            // Ignore cross-frame navigation errors.
        }
    }
    if (noticeHtml) {
        vmFrameWrap.innerHTML = noticeHtml;
    } else {
        vmFrameWrap.replaceChildren();
    }
    vmFrameWrap.dataset.loaded = "0";
    return Boolean(existing);
}

function launchDesktopVm(forceReload = false) {
    if (!vmFrameWrap) return;
    if (!window.crossOriginIsolated) {
        vmLaunchSeq++;
        vmFrameWrap.innerHTML = `<div class="vm-blocked"><strong>Cross-Origin Isolation required</strong><p>Zeo OS Desktop needs COOP/COEP headers for WebAssembly SharedArrayBuffer. Open over <code>https://zeolang.com/playground?mode=desktop</code>.</p></div>`;
        if (vmStatus) vmStatus.textContent = "COOP/COEP required";
        return;
    }
    const existing = vmFrameWrap.querySelector("iframe");
    if (!forceReload && existing) return;

    const seq = ++vmLaunchSeq;
    const hadExisting = existing ? teardownDesktopVm() : false;
    const url = buildVmUrl();
    syncVmLinks();
    vmFrameWrap.dataset.loaded = "0";
    if (vmStatus) vmStatus.textContent = "Booting Zeo OS (Linux/aarch64)…";

    const mountFrame = () => {
        if (seq !== vmLaunchSeq || !document.body.classList.contains("is-desktop-mode")) return;
        const frame = document.createElement("iframe");
        frame.className = "vm-frame";
        frame.title = "Zeo OS Linux Desktop Playground";
        frame.setAttribute("allow", "cross-origin-isolated; clipboard-read; clipboard-write");
        frame.src = url;
        frame.addEventListener("load", () => {
            if (seq !== vmLaunchSeq) return;
            vmFrameWrap.dataset.loaded = "1";
            if (vmStatus) vmStatus.textContent = "Zeo OS · Running";
        });
        vmFrameWrap.replaceChildren(frame);
    };

    if (hadExisting) {
        setTimeout(mountFrame, 150);
    } else {
        mountFrame();
    }
}

function setMode(mode) {
    const desktop = mode === "desktop";
    document.body.classList.toggle("is-desktop-mode", desktop);
    tabWasm?.classList.toggle("is-active", !desktop);
    tabVm?.classList.toggle("is-active", desktop);
    tabWasm?.setAttribute("aria-selected", String(!desktop));
    tabVm?.setAttribute("aria-selected", String(desktop));
    if (wasmPanel) wasmPanel.hidden = desktop;
    if (vmPanel) vmPanel.hidden = !desktop;
    syncBrowserUrl(mode);
    if (desktop) {
        syncVmLinks();
        void checkVmManifest();
        launchDesktopVm(false);
    } else if (vmFrameWrap) {
        vmLaunchSeq++;
        teardownDesktopVm();
    }
}

tabWasm?.addEventListener("click", () => setMode("wasm"));
vmBackWasm?.addEventListener("click", () => setMode("wasm"));
tabVm?.addEventListener("click", () => setMode("desktop"));
vmStorage?.addEventListener("change", () => {
    syncVmLinks();
    if (document.body.classList.contains("is-desktop-mode")) {
        syncBrowserUrl("desktop");
        launchDesktopVm(true);
    }
});
vmOpen?.addEventListener("change", () => {
    syncVmLinks();
    if (document.body.classList.contains("is-desktop-mode")) {
        syncBrowserUrl("desktop");
        launchDesktopVm(true);
    }
});

vmLaunch?.addEventListener("click", () => launchDesktopVm(true));
vmPopout?.addEventListener("click", () => {
    vmLaunchSeq++;
    if (teardownDesktopVm(`<div class="vm-blocked"><strong>Opened Zeo OS in a new tab</strong><p>The embedded desktop paused so the popped-out tab can own persistent OPFS storage. Click <strong>Reload</strong> to run it here again.</p></div>`)) {
        if (vmStatus) vmStatus.textContent = "Opened in new tab";
    }
});

const rawMode = initialSearch.get("mode");
const autoDesktop =
    rawMode === "desktop" ||
    (!rawMode &&
        (initialSearch.has("open") ||
            initialSearch.has("launch") ||
            initialSearch.has("storage") ||
            initialSearch.has("safe") ||
            initialSearch.has("data")));
if (autoDesktop) {
    setMode("desktop");
}

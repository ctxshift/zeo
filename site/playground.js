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
let highlightStarted = false;

function ensureHighlight() {
    if (highlightStarted || !source) return;
    highlightStarted = true;
    enableHighlighting(source, document.querySelector("#highlight")).catch(console.error);
}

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
let manifestVersion = "0.3.2";
const initialSearch = new URLSearchParams(window.location.search);

const safeExample = (() => {
    const raw = initialSearch.get("example");
    return raw && /^[a-zA-Z0-9_-]+$/.test(raw) ? raw : null;
})();
const customDataDisk = (() => {
    const d = initialSearch.get("data");
    return d && /^[a-zA-Z0-9_-]{1,32}$/.test(d) ? d : null;
})();
const savedDataDisk = customDataDisk && customDataDisk !== "temporary" ? customDataDisk : null;
const initialStorageParam = initialSearch.get("storage");
const initialSafe = initialSearch.get("safe") === "1" || initialSearch.get("safe") === "true";
const initialJit = initialSearch.get("jit");

function normalizeOpenTarget(raw) {
    if (!raw || raw === "ide") return "";
    if (raw === "pcmanfm") return "files";
    if (raw === "workspace") return safeExample ? "workspace" : "guide";
    if (["terminal", "lite-xl", "files", "guide", "settings", "wayland-demo"].includes(raw)) {
        return raw;
    }
    return "";
}

let effectiveOpen = normalizeOpenTarget(initialSearch.get("open") ?? initialSearch.get("launch"));

if (vmStorage && (initialSafe || initialStorageParam === "tmpfs" || initialStorageParam === "temporary" || customDataDisk === "temporary")) {
    vmStorage.value = "temporary";
}
if (vmOpen) {
    vmOpen.value = ["terminal", "lite-xl", "files", "guide"].includes(effectiveOpen)
        ? effectiveOpen
        : effectiveOpen === "workspace"
          ? "guide"
          : "";
}

let activeFrame = null;
let runningStorage = vmStorage?.value || "opfs";
let vmPhase = "idle";
let vmLaunchSeq = 0;
let pendingOpenTarget = null;
let guestBridgeLive = false;
let lastLiveStatus = { text: "Waiting to boot", state: "normal" };

function setVmStatus(text, state = "normal", record = true) {
    if (record) {
        lastLiveStatus = { text, state };
    }
    if (!vmStatus) return;
    vmStatus.textContent = text;
    vmStatus.classList.toggle("is-warning", state === "warning");
    vmStatus.classList.toggle("is-error", state === "error");
}

function hasPendingStorageChange() {
    return Boolean(activeFrame && vmStorage && vmStorage.value !== runningStorage);
}

function updateRestartCue() {
    const pending = hasPendingStorageChange();
    if (vmLaunch) {
        vmLaunch.textContent = pending ? "Apply & Restart" : "Reload";
        vmLaunch.classList.toggle("is-pending", pending);
    }
    if (pending) {
        setVmStatus("Storage changed — click Apply & Restart", "warning", false);
    } else if (activeFrame) {
        setVmStatus(lastLiveStatus.text, lastLiveStatus.state, false);
    }
}

function buildVmUrl() {
    const params = new URLSearchParams({ distro: "desktop" });
    if (vmStorage?.value === "temporary") {
        params.set("data", "temporary");
    } else if (savedDataDisk) {
        params.set("data", savedDataDisk);
    }
    if (effectiveOpen) {
        params.set("open", effectiveOpen);
    }
    if (initialJit === "0" || initialJit === "1") {
        params.set("jit", initialJit);
    }
    if (safeExample) {
        params.set("example", safeExample);
    }
    return `/playground/vm/?${params.toString()}`;
}

function syncBrowserUrl(mode) {
    try {
        const next = new URL(window.location.href);
        next.searchParams.delete("launch");
        next.searchParams.delete("safe");
        if (mode === "desktop") {
            next.searchParams.set("mode", "desktop");
            if (vmStorage?.value === "temporary") {
                next.searchParams.set("storage", "tmpfs");
            } else {
                next.searchParams.delete("storage");
                if (next.searchParams.get("data") === "temporary") {
                    next.searchParams.delete("data");
                }
            }
            if (effectiveOpen) next.searchParams.set("open", effectiveOpen);
            else next.searchParams.delete("open");
            if (safeExample) next.searchParams.set("example", safeExample);
            if (savedDataDisk) next.searchParams.set("data", savedDataDisk);
            if (initialJit === "0" || initialJit === "1") next.searchParams.set("jit", initialJit);
        } else {
            next.searchParams.delete("mode");
            next.searchParams.delete("storage");
            next.searchParams.delete("open");
            next.searchParams.delete("data");
            next.searchParams.delete("example");
            next.searchParams.delete("jit");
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

function sendGuestOpen(target) {
    if (!activeFrame?.contentWindow) return false;
    activeFrame.contentWindow.postMessage(
        {
            type: "zeo-desktop:action",
            action: "open",
            target,
            example: target === "guide" ? undefined : safeExample || undefined,
        },
        window.location.origin,
    );
    return true;
}

function flushPendingOpenToLiveGuest() {
    if (pendingOpenTarget === null) return;
    if (sendGuestOpen(pendingOpenTarget)) {
        pendingOpenTarget = null;
    }
}

async function checkVmManifest() {
    if (manifestChecked || !vmStatus) return;
    manifestChecked = true;
    try {
        const res = await fetch("/playground/vm/manifest.json", { cache: "no-store" });
        if (!res.ok) {
            vmStatus.title = "VM manifest unavailable";
            if (!activeFrame) {
                setVmStatus("VM manifest unavailable (not uploaded yet)", "error");
            }
            return;
        }
        const manifest = await res.json();
        const mib = manifest.totalBytes ? (manifest.totalBytes / (1024 * 1024)).toFixed(0) : "?";
        manifestVersion = manifest.zeoVersion || manifestVersion;
        vmStatus.title = `Zeo ${manifestVersion} image (${mib} MiB logical · demand-paged via HTTP Range)`;
        if (vmPhase === "booting" && lastLiveStatus.text.startsWith("Loading VM")) {
            setVmStatus(`Zeo ${manifestVersion} · Booting…`);
        }
    } catch {
        manifestChecked = false;
    }
}

function renderNotice(title, content, actions = []) {
    if (!vmFrameWrap) return;
    const card = document.createElement("div");
    card.className = "vm-blocked";

    const strong = document.createElement("strong");
    strong.textContent = title;
    const p = document.createElement("p");
    if (typeof content === "string") {
        p.textContent = content;
    } else if (Array.isArray(content)) {
        p.append(...content);
    }
    card.append(strong, p);

    if (actions.length > 0) {
        const row = document.createElement("div");
        row.className = "vm-blocked-actions";
        for (const item of actions) {
            const btn = document.createElement("button");
            btn.type = "button";
            btn.className = item.primary ? "vm-btn-primary" : "vm-mode-btn";
            btn.textContent = item.label;
            btn.addEventListener("click", item.onClick);
            row.appendChild(btn);
        }
        card.appendChild(row);
    }
    vmFrameWrap.replaceChildren(card);
}

function teardownDesktopVm() {
    if (!vmFrameWrap) return false;
    const hadFrame = Boolean(activeFrame);
    if (activeFrame) {
        try {
            activeFrame.src = "about:blank";
        } catch {
            // Ignore cross-frame navigation errors.
        }
        activeFrame = null;
    }
    vmFrameWrap.replaceChildren();
    vmFrameWrap.dataset.loaded = "0";
    return hadFrame;
}

function buildIsolationNoticeNodes() {
    const code = document.createElement("code");
    code.textContent = "SharedArrayBuffer";
    const link = document.createElement("a");
    link.href = "https://zeolang.com/playground?mode=desktop";
    link.textContent = "https://zeolang.com/playground?mode=desktop";
    return [
        document.createTextNode("Zeo OS Desktop needs COOP/COEP headers for WebAssembly "),
        code,
        document.createTextNode(". Open "),
        link,
        document.createTextNode("."),
    ];
}

function launchDesktopVm(forceReload = false) {
    if (!vmFrameWrap) return;
    if (!window.crossOriginIsolated) {
        vmLaunchSeq++;
        activeFrame = null;
        vmPhase = "blocked";
        renderNotice(
            "Cross-Origin Isolation required",
            buildIsolationNoticeNodes(),
            [{ label: "Switch to Quick Runner", primary: true, onClick: () => setMode("wasm", true) }],
        );
        setVmStatus("COOP/COEP required", "error");
        return;
    }
    if (!forceReload && activeFrame) return;

    const seq = ++vmLaunchSeq;
    const hadExisting = activeFrame ? teardownDesktopVm() : false;
    pendingOpenTarget = null;
    guestBridgeLive = false;
    runningStorage = vmStorage?.value || "opfs";
    const url = buildVmUrl();
    syncVmLinks();
    vmFrameWrap.dataset.loaded = "0";
    vmPhase = "booting";
    setVmStatus(`Zeo ${manifestVersion} · Loading VM runtime…`);
    updateRestartCue();

    const mountFrame = () => {
        if (seq !== vmLaunchSeq || !document.body.classList.contains("is-desktop-mode")) return;
        const frame = document.createElement("iframe");
        frame.className = "vm-frame";
        frame.title = "Zeo OS Linux Desktop Playground";
        frame.setAttribute("allow", "cross-origin-isolated; clipboard-read; clipboard-write");
        frame.src = url;
        activeFrame = frame;
        frame.addEventListener("load", () => {
            if (seq !== vmLaunchSeq || frame !== activeFrame) return;
            if (vmPhase === "booting") {
                setVmStatus(`Zeo ${manifestVersion} · Booting Linux…`);
            }
        });
        vmFrameWrap.replaceChildren(frame);
    };

    if (hadExisting) {
        setTimeout(mountFrame, 150);
    } else {
        mountFrame();
    }
}

window.addEventListener("message", (event) => {
    if (event.origin !== window.location.origin) return;
    if (!activeFrame || event.source !== activeFrame.contentWindow) return;
    const data = event.data;
    if (!data || data.type !== "zeo-desktop:state") return;

    if (data.status === "booting") {
        vmPhase = "booting";
        guestBridgeLive = true;
        flushPendingOpenToLiveGuest();
        const detail = typeof data.detail === "string" && data.detail ? data.detail : "Booting…";
        setVmStatus(`Zeo ${manifestVersion} · ${detail}`);
        updateRestartCue();
        return;
    }

    if (data.status === "ready") {
        vmPhase = "ready";
        guestBridgeLive = true;
        if (vmFrameWrap) vmFrameWrap.dataset.loaded = "1";
        if (data.opfsLockedFallback) {
            setVmStatus(`Zeo ${manifestVersion} · Temporary RAM (another tab owns saved disk)`, "warning");
        } else if (data.effectiveStorage === "tmpfs") {
            setVmStatus(`Zeo ${manifestVersion} · Safe Mode (tmpfs)`);
        } else {
            setVmStatus(`Zeo ${manifestVersion} · Ready`);
        }
        updateRestartCue();
        flushPendingOpenToLiveGuest();
        return;
    }

    if (data.status === "error") {
        const msg = typeof data.detail === "string" && data.detail ? data.detail : "Unexpected boot error.";
        teardownDesktopVm();
        vmPhase = "error";
        pendingOpenTarget = null;
        guestBridgeLive = false;
        setVmStatus("Boot failed", "error");
        renderNotice("Zeo OS Desktop failed to boot", msg, [
            { label: "Retry", primary: true, onClick: () => launchDesktopVm(true) },
            { label: "Switch to Quick Runner", primary: false, onClick: () => setMode("wasm", true) },
        ]);
    }
});

function setMode(mode, moveFocus = false) {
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
        if (!activeFrame && vmPhase !== "popped" && vmPhase !== "blocked" && vmPhase !== "error") {
            launchDesktopVm(false);
        }
        if (moveFocus) {
            vmBackWasm?.focus();
        }
    } else {
        ensureHighlight();
        if (moveFocus) {
            tabWasm?.focus();
        }
    }
}

tabWasm?.addEventListener("click", () => setMode("wasm", true));
vmBackWasm?.addEventListener("click", () => setMode("wasm", true));
tabVm?.addEventListener("click", () => setMode("desktop", true));
vmStorage?.addEventListener("change", () => {
    syncVmLinks();
    if (!document.body.classList.contains("is-desktop-mode")) return;
    syncBrowserUrl("desktop");
    if (activeFrame) {
        updateRestartCue();
    } else if (vmPhase !== "popped" && vmPhase !== "blocked" && vmPhase !== "error") {
        launchDesktopVm(true);
    }
});
vmOpen?.addEventListener("change", () => {
    effectiveOpen = vmOpen.value;
    syncVmLinks();
    if (!document.body.classList.contains("is-desktop-mode")) return;
    syncBrowserUrl("desktop");
    const guestTarget = effectiveOpen || "ide";
    if (vmPhase === "ready" && sendGuestOpen(guestTarget)) {
        pendingOpenTarget = null;
        return;
    }
    if (activeFrame && vmPhase === "booting") {
        if (guestBridgeLive && sendGuestOpen(guestTarget)) {
            pendingOpenTarget = null;
        } else {
            pendingOpenTarget = guestTarget;
        }
        return;
    }
    if (!activeFrame && vmPhase !== "popped" && vmPhase !== "blocked" && vmPhase !== "error") {
        launchDesktopVm(false);
    }
});

vmLaunch?.addEventListener("click", () => launchDesktopVm(true));
vmPopout?.addEventListener("click", () => {
    vmLaunchSeq++;
    const hadSession = teardownDesktopVm();
    vmPhase = "popped";
    pendingOpenTarget = null;
    updateRestartCue();
    if (hadSession || vmFrameWrap) {
        renderNotice(
            "Opening a new session in a separate tab",
            "The embedded desktop was stopped so the new tab can own persistent OPFS storage. Any unsaved state in this embedded frame is discarded.",
            [{ label: "Reload Here", primary: true, onClick: () => launchDesktopVm(true) }],
        );
        setVmStatus("Opened in new tab");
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
            initialSearch.has("data") ||
            Boolean(safeExample)));
if (autoDesktop) {
    setMode("desktop");
} else {
    ensureHighlight();
}

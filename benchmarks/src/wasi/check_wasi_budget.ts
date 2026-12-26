import { cli, readJson, runCli } from "../shared/harness.ts";
import { choiceOption, textOption } from "../shared/specialty.ts";

const budget = {
    windows: {
        command: { cold: [5, 4.5], warm: [0.75, 0.75], edit: [5, 4.5], bytes: [900_000, 650_000], startup: 0.08, peak: 30_000 },
        custom: { cold: 2, warm: 0.6, edit: 2, bytes: 220_000, startup: 0.08, peak: 30_000 },
        http: { build: 2, bytes: 130_000, startup: 0.6, peak: 40_000, rate: 40_000, ratio: 0.8 },
    },
    wsl: {
        command: { cold: [8, 6], warm: [2.5, 2.5], edit: [8, 6], bytes: [900_000, 650_000], startup: 0.05, peak: 30_000 },
        custom: { cold: 2, warm: 0.8, edit: 2, bytes: 220_000, startup: 0.05, peak: 30_000 },
        http: { build: 2.5, bytes: 130_000, startup: 0.2, peak: 45_000, rate: 20_000, ratio: 0.8 },
    },
};
type Host = keyof typeof budget;
const profiles = ["iteration", "shipping"] as const;
type Profile = typeof profiles[number];
type Report<T, S = { profile: string }> = {
    host: string; failure?: string; notes: string; compiler: { sha256: string };
    samples: S[]; world_version?: string; summary: Record<Profile, T>;
};
type Component = Report<Record<string, number>>;
type HttpArtifact = { bytes: number; startup_seconds: number; peak_kib: number; requests_per_second: number };
type Http = Report<{ zeo_build_seconds: number; zeo: HttpArtifact; c: HttpArtifact },
    { profile: string; artifacts: { zeo: { errors: number }; c: { errors: number } } }>;

const positiveRate = (value: unknown): value is number =>
    typeof value === "number" && Number.isFinite(value) && value > 0;

function report<T extends Component | Http>(path: string, host: Host): T {
    const data = readJson<T>(path);
    if (!data.host.startsWith(host === "windows" ? "Windows" : "Linux") || "failure" in data) {
        throw new Error(`${path}: wrong host or failed benchmark`);
    }
    if (!data.notes || !data.compiler?.sha256) throw new Error(`${path}: missing notes or compiler hash`);
    for (const profile of profiles) {
        if (data.samples.filter(row => row.profile === profile).length < 3) throw new Error(`${path}: fewer than three ${profile} samples`);
    }
    return data;
}

function check(host: Host, command: Component, custom: Component, http: Http): string[] {
    const failures: string[] = [], limits = budget[host];
    function compare(label: string, value: number, limit: number, floor = false): void {
        if (!Number.isFinite(value) || value < 0) failures.push(`${label}: missing or invalid measurement`);
        else if (floor ? value < limit : value > limit) {
            failures.push(`${label}: ${value.toFixed(3)} ${floor ? "below" : "exceeds"} ${limit.toFixed(3)}`);
        }
    }
    if (command.world_version !== "0.3.1") failures.push("command must select WASI 0.3.1");
    for (const [index, profile] of profiles.entries()) {
        for (const [name, data] of [["command", command], ["custom", custom]] as const) {
            const row = data.summary[profile];
            for (const [key, field] of [
                ["cold", "zeo_cold_seconds"], ["warm", "zeo_unchanged_seconds"], ["edit", "zeo_edit_seconds"],
                ["bytes", "zeo_bytes"], ["startup", "zeo_startup_seconds"], ["peak", "zeo_peak_kib"],
            ] as const) {
                const limit = limits[name][key];
                compare(`${name}/${profile}/${key}`, row[field], Array.isArray(limit) ? limit[index] : limit);
            }
        }
        const row = http.summary[profile], { zeo, c } = row;
        for (const [key, value] of [["build", row.zeo_build_seconds], ["bytes", zeo.bytes],
            ["startup", zeo.startup_seconds], ["peak", zeo.peak_kib]] as const) {
            compare(`http/${profile}/${key}`, value, limits.http[key]);
        }
        compare(`http/${profile}/rate`, zeo.requests_per_second, limits.http.rate, true);
        const ratioLabel = `http/${profile}/C ratio`;
        if (positiveRate(zeo.requests_per_second) && positiveRate(c.requests_per_second)) {
            compare(ratioLabel, zeo.requests_per_second / c.requests_per_second, limits.http.ratio, true);
        } else {
            failures.push(`${ratioLabel}: missing or invalid request rate`);
        }
    }
    if (http.samples.some(row => row.artifacts.zeo.errors !== 0 || row.artifacts.c.errors !== 0)) failures.push("HTTP load reported errors");
    return failures;
}

await runCli(import.meta.main, async () => {
    const args = cli("src/wasi/check_wasi_budget.ts --host windows|wsl --command REPORT --custom REPORT --http REPORT", {
        host: choiceOption(["windows", "wsl"]), command: textOption, custom: textOption, http: textOption,
    });
    if (!args) return 0;
    const host = args.required("host") as Host;
    const paths = [args.required("command"), args.required("custom"), args.required("http")];
    let failures: string[];
    try {
        failures = check(host, report<Component>(paths[0], host), report<Component>(paths[1], host), report<Http>(paths[2], host));
    } catch (error) {
        failures = [error instanceof Error ? error.message : String(error)];
    }
    for (const failure of failures) console.log("FAIL " + failure);
    if (!failures.length) console.log(`PASS ${host} WASI 0.3.1 budgets`);
    return Number(failures.length > 0);
});

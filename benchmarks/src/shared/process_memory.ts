import { command } from "../shared/harness.ts";
import { requireExit, windows } from "../shared/specialty.ts";

// Keep a handle open through WaitForExit so even short-lived processes can
// be measured. The child inherits the wrapper's stdout and stderr handles.
const windowsMonitor = String.raw`
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;

public static class WorkingSet {
    [StructLayout(LayoutKind.Sequential)]
    private struct Counters {
        public uint Size, PageFaultCount;
        public UIntPtr PeakWorkingSet, WorkingSet, QuotaPeakPagedPool, QuotaPagedPool,
            QuotaPeakNonPagedPool, QuotaNonPagedPool, Pagefile, PeakPagefile;
    }

    [DllImport("psapi.dll", SetLastError=true)]
    private static extern bool GetProcessMemoryInfo(IntPtr process, ref Counters values, uint size);

    public static ulong PeakKiB(IntPtr process) {
        Counters values = new Counters();
        values.Size = (uint)Marshal.SizeOf(typeof(Counters));
        if (!GetProcessMemoryInfo(process, ref values, values.Size))
            throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
        return (values.PeakWorkingSet.ToUInt64() + 1023) / 1024;
    }
}
"@
$payload = ConvertFrom-Json $env:ZEO_BENCHMARK_PROCESS
$info = New-Object Diagnostics.ProcessStartInfo
$info.FileName = $payload.file
$info.Arguments = $payload.arguments
$info.UseShellExecute = $false
$info.EnvironmentVariables.Remove('ZEO_BENCHMARK_PROCESS')
$start = [Diagnostics.Stopwatch]::GetTimestamp()
[Console]::Error.WriteLine("ZEO_STARTED_QPC=$start/$([Diagnostics.Stopwatch]::Frequency)")
$process = [Diagnostics.Process]::Start($info)
try {
    $handle = $process.Handle
    $process.WaitForExit()
    $elapsed = ([Diagnostics.Stopwatch]::GetTimestamp() - $start) / [double][Diagnostics.Stopwatch]::Frequency
    [Console]::Error.WriteLine("ZEO_SECONDS=" + $elapsed.ToString('R', [Globalization.CultureInfo]::InvariantCulture))
    [Console]::Error.WriteLine("ZEO_PEAK_KIB=" + [WorkingSet]::PeakKiB($handle))
    exit $process.ExitCode
} finally {
    $process.Dispose()
}
`;

function windowsArgument(value: string): string {
    return '"' + value.replace(/(\\*)"/g, '$1$1\\"').replace(/\\+$/, '$&$&') + '"';
}

export function memoryCommand(args: string[]) {
    if (process.platform === "darwin") return { args: ["/usr/bin/time", "-l", ...args], env: undefined };
    if (!windows) return { args: ["/usr/bin/time", "-f", "ZEO_PEAK_KIB=%M", ...args], env: undefined };
    return {
        args: ["powershell.exe", "-NoProfile", "-NonInteractive", "-EncodedCommand", Buffer.from(windowsMonitor, "utf16le").toString("base64")],
        env: { ...process.env, ZEO_BENCHMARK_PROCESS: JSON.stringify({
            file: args[0], arguments: args.slice(1).map(windowsArgument).join(" "),
        }) },
    };
}

export function peakKiB(stderr: string, platform = process.platform): number {
    const mac = platform === "darwin";
    const peak = mac ? /^\s*(\d+)\s+maximum resident set size\s*$/m.exec(stderr)
        : /^ZEO_PEAK_KIB=(\d+)\r?$/m.exec(stderr);
    if (!peak) throw new Error(`peak working set was not reported: ${stderr}`);
    return mac ? Math.ceil(Number(peak[1]) / 1024) : Number(peak[1]);
}

export async function measuredCommand(args: string[], cwd?: string, timeout = 300) {
    const launch = memoryCommand(args);
    const result = await command(launch.args, timeout, launch.env, undefined, { cwd });
    if (result.launch_error || result.timeout || result.interrupted) requireExit(result, args);
    const interval = /^ZEO_SECONDS=(\S+)\r?$/m.exec(result.stderr);
    if (windows && (!interval || !Number.isFinite(Number(interval[1])))) {
        throw new Error(`Windows process timer did not report a duration: ${result.stderr}`);
    }
    return { ...result, seconds: interval ? Number(interval[1]) : result.seconds,
        peak_kib: peakKiB(result.stderr), stderr: result.stderr.replace(/^ZEO_(?:PEAK_KIB|SECONDS|STARTED_QPC)=.*(?:\r?\n|$)/gm, "") };
}

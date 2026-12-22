function Test-ReplayTcp($endpoints) {
    foreach ($endpoint in $endpoints) {
        $address = [Net.IPAddress]::Parse($endpoint.address)
        $socket = [Net.Sockets.TcpClient]::new($address.AddressFamily)
        try {
            $pending = $socket.BeginConnect($address, $endpoint.port, $null, $null)
            if (!$pending.AsyncWaitHandle.WaitOne(10000)) {
                $status = 'timeout'
            } else {
                $socket.EndConnect($pending)
                $status = 'connected'
            }
        } catch {
            $errorDetail = $_.Exception.GetBaseException()
            if ($errorDetail -isnot [Net.Sockets.SocketException]) { throw }
            $status = $errorDetail.SocketErrorCode.ToString()
        } finally {
            $socket.Dispose()
        }
        [ordered]@{
            name = $endpoint.name
            address = $endpoint.address
            port = $endpoint.port
            status = $status
        }
    }
}

function Confirm-ReplayTcp($observed, $endpoints, [string]$expected) {
    if ($observed -isnot [array] -or !$endpoints.Count -or $observed.Count -ne $endpoints.Count) {
        throw 'Incomplete connectivity control'
    }
    for ($index = 0; $index -lt $endpoints.Count; $index++) {
        $actual = $observed[$index]
        $endpoint = $endpoints[$index]
        if (($actual -isnot [pscustomobject] -and $actual -isnot [Collections.IDictionary]) -or
            $actual.name -isnot [string] -or $actual.address -isnot [string] -or
            ($actual.port -isnot [int] -and $actual.port -isnot [long]) -or
            $actual.port -lt 1 -or $actual.port -gt 65535 -or $actual.status -isnot [string]) {
            throw "Invalid connectivity record for $($endpoint.name)"
        }
        if ($actual.name -cne $endpoint.name -or $actual.address -cne $endpoint.address -or
            $actual.port -ne $endpoint.port -or $actual.status -cne $expected) {
            throw "Expected $expected for $($endpoint.name), observed $($actual.status)"
        }
    }
}

function Read-ReplayJsonObject([string]$json) {
    if (!$json.TrimStart().StartsWith('{', [StringComparison]::Ordinal)) {
        throw 'Expected a JSON object'
    }
    $json | ConvertFrom-Json -ErrorAction Stop
}

function Confirm-ReplayWorkerReport([string]$json, [string]$sid, $endpoints, [string]$expected) {
    $report = Read-ReplayJsonObject $json
    if ($report.sid -isnot [string] -or $report.sid -cne $sid) {
        throw 'Unexpected connectivity probe identity'
    }
    Confirm-ReplayTcp $report.endpoints $endpoints $expected
    $report
}

function Add-ReplayNetworkRecord([string]$path, [string]$phase, [string]$identity, $observed) {
    $record = @{ phase = $phase; identity = $identity; endpoints = $observed } |
        ConvertTo-Json -Depth 4 -Compress
    [IO.File]::AppendAllText($path, $record + "`n", [Text.UTF8Encoding]::new($false, $true))
}

function Confirm-ReplayNetworkLog([byte[]]$bytes, $endpoints) {
    $expectedRecords = @(
        'before-policy agent connected'
        'before-policy worker-child connected'
        'before-replay agent connected'
        'before-replay worker-child AccessDenied'
        'after-replay agent connected'
        'after-replay worker-child AccessDenied'
        'after-policy worker-child connected'
    )
    $lines = [Text.UTF8Encoding]::new($false, $true).GetString($bytes).Split("`n")
    if ($lines.Count -ne ($expectedRecords.Count + 1) -or $lines[-1] -ne '') {
        throw 'Incomplete connectivity log'
    }
    for ($index = 0; $index -lt $expectedRecords.Count; $index++) {
        $phase, $identity, $status = $expectedRecords[$index].Split(' ')
        $record = Read-ReplayJsonObject $lines[$index]
        if ($record.phase -isnot [string] -or $record.phase -cne $phase -or
            $record.identity -isnot [string] -or $record.identity -cne $identity) {
            throw "Unexpected connectivity record for $phase $identity"
        }
        Confirm-ReplayTcp $record.endpoints $endpoints $status
    }
}

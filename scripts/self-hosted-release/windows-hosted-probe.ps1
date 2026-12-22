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
    if ($observed.Count -ne $endpoints.Count -or !$endpoints.Count) {
        throw 'Incomplete connectivity control'
    }
    for ($index = 0; $index -lt $endpoints.Count; $index++) {
        $actual = $observed[$index]
        $endpoint = $endpoints[$index]
        if ($actual.name -cne $endpoint.name -or $actual.address -cne $endpoint.address -or
            $actual.port -ne $endpoint.port -or $actual.status -cne $expected) {
            throw "Expected $expected for $($endpoint.name), observed $($actual.status)"
        }
    }
}

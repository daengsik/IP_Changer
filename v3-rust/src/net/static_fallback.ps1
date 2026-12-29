    $ip = '__IP__'
    $adpt = Get-NetAdapter -ErrorAction Stop | Where-Object { $_.InterfaceGuid -eq '__GUID__' }
    if (-not $adpt) { throw 'No MSFT_NetAdapter objects found' }
    $ifIdx = $adpt.ifIndex
    $moved = @()
    foreach ($store in @('ActiveStore', 'PersistentStore')) {
        $dups = @(Get-NetIPAddress -AddressFamily IPv4 -IPAddress $ip -PolicyStore $store -ErrorAction SilentlyContinue | Where-Object { $_.InterfaceIndex -ne $ifIdx })
        foreach ($d in $dups) {
            if ($d.InterfaceAlias -and ($moved -notcontains $d.InterfaceAlias)) { $moved += $d.InterfaceAlias }
            Remove-NetIPAddress -InterfaceIndex $d.InterfaceIndex -IPAddress $ip -AddressFamily IPv4 -PolicyStore $store -Confirm:$false -ErrorAction SilentlyContinue
        }
    }
    Set-NetIPInterface -InterfaceIndex $ifIdx -AddressFamily IPv4 -Dhcp Disabled -ErrorAction SilentlyContinue
    Set-NetIPInterface -InterfaceIndex $ifIdx -AddressFamily IPv4 -Dhcp Disabled -PolicyStore PersistentStore -ErrorAction SilentlyContinue
    $reg = "HKLM:\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces\$($adpt.InterfaceGuid)"
    if ($adpt.Status -ne 'Up' -and (Test-Path $reg)) {
        Set-ItemProperty -Path $reg -Name EnableDHCP -Value 0 -ErrorAction SilentlyContinue
    }
    foreach ($store in @('ActiveStore', 'PersistentStore')) {
        Remove-NetIPAddress -InterfaceIndex $ifIdx -AddressFamily IPv4 -PolicyStore $store -Confirm:$false -ErrorAction SilentlyContinue
        Remove-NetRoute -InterfaceIndex $ifIdx -AddressFamily IPv4 -DestinationPrefix '0.0.0.0/0' -PolicyStore $store -Confirm:$false -ErrorAction SilentlyContinue
    }
    if ($moved.Count -gt 0) { Start-Sleep -Milliseconds 150 }
    New-NetIPAddress -InterfaceIndex $ifIdx -AddressFamily IPv4 -IPAddress $ip -PrefixLength __PREFIX__ __GATEWAY__ -ErrorAction Stop | Out-Null
    __DNS__
    foreach ($m in $moved) { Write-Output ('MOVED: ' + $m) }

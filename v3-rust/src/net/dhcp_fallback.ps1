    $adpt = Get-NetAdapter -ErrorAction Stop | Where-Object { $_.InterfaceGuid -eq '__GUID__' }
    if (-not $adpt) { throw 'No MSFT_NetAdapter objects found' }
    $ifIdx = $adpt.ifIndex
    foreach ($store in @('ActiveStore', 'PersistentStore')) {
        Remove-NetIPAddress -InterfaceIndex $ifIdx -AddressFamily IPv4 -PolicyStore $store -Confirm:$false -ErrorAction SilentlyContinue
        Remove-NetRoute -InterfaceIndex $ifIdx -AddressFamily IPv4 -DestinationPrefix '0.0.0.0/0' -PolicyStore $store -Confirm:$false -ErrorAction SilentlyContinue
    }
    Set-NetIPInterface -InterfaceIndex $ifIdx -AddressFamily IPv4 -Dhcp Enabled -ErrorAction Stop
    Set-DnsClientServerAddress -InterfaceIndex $ifIdx -ResetServerAddresses -ErrorAction SilentlyContinue
    $adpt | Restart-NetAdapter -Confirm:$false -ErrorAction SilentlyContinue

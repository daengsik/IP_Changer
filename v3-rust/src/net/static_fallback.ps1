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
    $regBase = 'HKLM:\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces'
    $connBase = 'HKLM:\SYSTEM\CurrentControlSet\Control\Network\{4D36E972-E325-11CE-BFC1-08002BE10318}'
    if (Test-Path $regBase) {
        Get-ChildItem $regBase -ErrorAction SilentlyContinue | ForEach-Object {
            if ($_.PSChildName -ine $adpt.InterfaceGuid) {
                $p = Get-ItemProperty -Path $_.PSPath -ErrorAction SilentlyContinue
                if ($p -and $p.EnableDHCP -eq 0 -and $p.IPAddress) {
                    $ips = @($p.IPAddress)
                    if ($ips -contains $ip) {
                        $masks = @($p.SubnetMask)
                        $restIps = @()
                        $restMasks = @()
                        for ($i = 0; $i -lt $ips.Count; $i++) {
                            if ($ips[$i] -ne $ip) {
                                $restIps += $ips[$i]
                                if ($i -lt $masks.Count) { $restMasks += $masks[$i] }
                            }
                        }
                        if ($restIps.Count -eq 0) {
                            Set-ItemProperty -Path $_.PSPath -Name EnableDHCP -Value 1 -ErrorAction SilentlyContinue
                            Set-ItemProperty -Path $_.PSPath -Name IPAddress -Value ([string[]]@()) -ErrorAction SilentlyContinue
                            Set-ItemProperty -Path $_.PSPath -Name SubnetMask -Value ([string[]]@()) -ErrorAction SilentlyContinue
                            Set-ItemProperty -Path $_.PSPath -Name DefaultGateway -Value ([string[]]@()) -ErrorAction SilentlyContinue
                        } else {
                            Set-ItemProperty -Path $_.PSPath -Name IPAddress -Value ([string[]]$restIps) -ErrorAction SilentlyContinue
                            if ($restMasks.Count -eq $restIps.Count) {
                                Set-ItemProperty -Path $_.PSPath -Name SubnetMask -Value ([string[]]$restMasks) -ErrorAction SilentlyContinue
                            }
                        }
                        $connKey = "$connBase\$($_.PSChildName)\Connection"
                        $label = (Get-ItemProperty -Path $connKey -Name Name -ErrorAction SilentlyContinue).Name
                        if (-not $label) { $label = '분리된 어댑터' }
                        if ($moved -notcontains $label) { $moved += $label }
                    }
                }
            }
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

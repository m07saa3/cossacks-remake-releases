# Разбор результатов запуска пакета без файловых операций и запуска процессов.
function Get-RejoinAssignmentOffset([string]$Log, [string]$NewPeer, [int]$DropOffset) {
    # Файл читается одновременно с записью. Ждём конца строки, иначе
    # «сторона 10» на коротком чтении выглядела бы как «сторона 1».
    $peer = [regex]::Escape($NewPeer)
    $rows = [regex]::Matches($Log, "(?m)^\[net-host\] guest \(peer=$peer\) → ([^\r\n]*)\r?\n")
    if (!$rows.Count) { return -1 }
    if ($rows.Count -ne 1 -or $rows[0].Groups[1].Value -cne 'сторона 1') {
        throw 'После возврата гость должен получить сторону 1 ровно один раз'
    }
    if ($DropOffset -lt 0 -or $rows[0].Index -le $DropOffset) {
        throw 'Сторона выдана до отключения прежнего гостя'
    }
    return $rows[0].Index
}

function Assert-PackageReplay([string]$Log) {
    $row = [regex]::Match($Log, '\AOK: match-42\.replay hash=([0-9a-f]{16}) ticks=10(?: ([^\r\n]*))?\r?\n?\z')
    if (!$row.Success -or $row.Groups[1].Value -eq '0000000000000000' -or
        $row.Groups[2].Value -match '(?:^|\s)(?:hash=|ticks=|OK:)') {
        throw 'Не подтверждены 10 тиков и хеш match-42.replay'
    }
}

# На входе stdout одного процесса. Последняя строка может ещё дописываться.
function Read-ClientHashReports([string]$Log, [int]$Side) {
    $byTick = @{}
    $period = 0L
    $last = -1L
    foreach ($line in [regex]::Matches($Log, '(?m)^CR_STATE_HASH[^\r\n]*\r?\n')) {
        if ($line.Value -cnotmatch '^CR_STATE_HASH side=([01]) tick=([0-9]+) hash=([0-9a-f]{16}) period=([1-9][0-9]*)\r?\n\z') {
            throw 'Некорректная сводка хеша клиента'
        }
        $tick = [long]$Matches[2]
        $step = [long]$Matches[4]
        if ([int]$Matches[1] -ne $Side -or $tick % $step -ne 0) {
            throw "Неверная сторона или граница отчёта: side=$Side tick=$tick"
        }
        if ($period -and ($step -ne $period -or $tick -ne $last + $period)) {
            throw "Разрыв последовательности хешей: side=$Side tick=$last->$tick"
        }
        $byTick[$tick] = $Matches[3]
        $last = $tick
        $period = $step
    }
    return [pscustomobject]@{ ByTick = $byTick; Period = $period }
}

function Compare-ClientHashReports([string]$HostLog, [string]$GuestLog, [long]$AfterTick) {
    $local = Read-ClientHashReports $HostLog 0
    $guest = Read-ClientHashReports $GuestLog 1
    if ($local.Period -and $guest.Period -and $local.Period -ne $guest.Period) {
        throw 'У клиентов разные периоды сверки'
    }
    $count = 0
    $last = -1L
    foreach ($tick in $guest.ByTick.Keys) {
        if (!$local.ByTick.ContainsKey($tick)) { continue }
        if ($guest.ByTick[$tick] -cne $local.ByTick[$tick]) {
            throw "Хеши клиентов расходятся на тике $tick"
        }
        if ($tick -gt $AfterTick) {
            $count++
            if ($tick -gt $last) { $last = $tick }
        }
    }
    return [pscustomobject]@{ Checks = $count; LastTick = $last; Hash = $local.ByTick[$last] }
}

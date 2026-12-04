<#
.SYNOPSIS
  Diagnóstico do Argus no Windows, somente leitura.

.DESCRIPTION
  Lê os logs de turno do Argus (%APPDATA%\argus\logs) e responde três perguntas:

    1. Linha de comando: qual o tamanho da linha que o Argus montou para cada
       turno e o que pesa nela. O Windows recusa acima de 32.767 caracteres
       com o erro 206; um wrapper .cmd recusa já acima de 8.191.
    2. Subagentes em segundo plano: quais foram soltos e nunca receberam o
       aviso de fim (task_notification), e se a CLI mandou o task_updated.
    3. Uso: turnos por projeto, provedor, modelo e dia; falhas e tempos.

  Não grava nada fora do relatório, não mexe no banco e não mostra pedido,
  resposta nem aviso de sistema: só contagens, tamanhos e nomes de pasta.
  Mesmo assim, confira o relatório antes de compartilhar (nomes de projeto
  podem identificar cliente).

.PARAMETER Dias
  Quantos dias de log olhar (padrão 14).

.PARAMETER Perfil
  "argus" (instalado, padrão) ou "argus-dev".

.PARAMETER Tarefa
  Só os logs de uma tarefa (número da sessão), para investigar um caso.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File .\scripts\diagnostico.ps1
  powershell -ExecutionPolicy Bypass -File .\scripts\diagnostico.ps1 -Tarefa 95
#>
[CmdletBinding()]
param(
    [int]$Dias = 14,
    [ValidateSet("argus", "argus-dev")][string]$Perfil = "argus",
    [int]$Tarefa = 0
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version 2

$dados = Join-Path $env:APPDATA $Perfil
$pastaLogs = Join-Path $dados "logs"
$relatorio = Join-Path $env:TEMP ("argus-diagnostico-{0:yyyyMMdd-HHmm}.txt" -f (Get-Date))
$saida = New-Object System.Collections.Generic.List[string]

function Diga([string]$texto = "") {
    $saida.Add($texto)
    Write-Host $texto
}

function Titulo([string]$texto) {
    Diga ""
    Diga ("== " + $texto + " " + ("=" * [Math]::Max(0, 70 - $texto.Length)))
}

function Num([double]$n) {
    # Números em pt-BR (1.234), como na interface.
    return $n.ToString("N0", [Globalization.CultureInfo]::GetCultureInfo("pt-BR"))
}

if (-not (Test-Path -LiteralPath $pastaLogs)) {
    Write-Error "Pasta de logs não encontrada: $pastaLogs"
    exit 1
}

# ---------------------------------------------------------------------------
Titulo "Ambiente"
$app = Get-ItemProperty -Path @(
    "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*",
    "HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*"
) -ErrorAction SilentlyContinue | Where-Object { $_.PSObject.Properties["DisplayName"] -and $_.DisplayName -like "Argus*" } | Select-Object -First 1
if ($app) {
    $ver = if ($app.PSObject.Properties["DisplayVersion"]) { $app.DisplayVersion } else { "" }
    Diga ("Argus instalado : {0} {1}" -f $app.DisplayName, $ver)
} else { Diga "Argus instalado : não encontrado no registro" }

$cli = Get-Command claude -ErrorAction SilentlyContinue | Select-Object -First 1
if ($cli) {
    $ext = [IO.Path]::GetExtension($cli.Source).ToLower()
    Diga ("CLI do claude   : {0} ({1})" -f $cli.Source, $ext)
    if ($ext -eq ".cmd" -or $ext -eq ".bat") {
        Diga "  ATENÇÃO: wrapper .cmd passa pelo cmd.exe, que corta a linha em 8.191 caracteres."
    }
    try {
        $versao = (& $cli.Source --version 2>$null | Select-Object -First 1)
        Diga ("Versão da CLI   : {0}" -f $versao)
    } catch { Diga "Versão da CLI   : não respondeu" }
} else {
    Diga "CLI do claude   : não está no PATH"
}

$permitidos = Join-Path $dados "allowed_tools.json"
if (Test-Path -LiteralPath $permitidos) {
    Diga ("allowed_tools   : {0} bytes" -f (Num (Get-Item -LiteralPath $permitidos).Length))
}
$arqPerm = Join-Path $dados "permissoes"
if (Test-Path -LiteralPath $arqPerm) {
    Diga ("permissoes\     : {0} arquivo(s) de --settings (correção do erro 206 ativa)" -f @(Get-ChildItem -LiteralPath $arqPerm -Filter *.json).Count)
} else {
    Diga "permissoes\     : não existe (versão sem a correção do erro 206)"
}

# ---------------------------------------------------------------------------
$desde = (Get-Date).AddDays(-$Dias)
$arquivos = @(Get-ChildItem -LiteralPath $pastaLogs -Filter *.log | Where-Object {
    $_.LastWriteTime -ge $desde -and $_.Name -match '^(claude|opencode|codex|gemini)-(\d+)-(\d+)\.log$' -and
    ($Tarefa -eq 0 -or [int]$Matches[2] -eq $Tarefa)
} | Sort-Object LastWriteTime)

Titulo ("Logs (últimos {0} dias{1})" -f $Dias, $(if ($Tarefa) { ", tarefa $Tarefa" } else { "" }))
Diga ("Pasta           : {0}" -f $pastaLogs)
Diga ("Arquivos        : {0} ({1} MB)" -f (Num $arquivos.Count), [Math]::Round((($arquivos | Measure-Object Length -Sum).Sum / 1MB), 1))
if ($arquivos.Count -eq 0) {
    Diga "Nada para analisar."
    $saida | Set-Content -LiteralPath $relatorio -Encoding UTF8
    exit 0
}

# Opções cujo tamanho interessa na linha de comando. O log junta os argumentos
# com espaço, então a divisão é feita só nestas opções conhecidas.
$opcoes = @("--allowedTools", "--disallowedTools", "--append-system-prompt", "--system-prompt",
    "--add-dir", "--mcp-config", "--settings", "--model", "--resume", "--permission-mode",
    "--input-format", "--output-format", "--include-partial-messages", "--verbose", "--fallback-model")
$regexOpcao = '(?<= )(' + (($opcoes | ForEach-Object { [regex]::Escape($_) }) -join '|') + ')(?= |$)'

$turnos = New-Object System.Collections.Generic.List[object]
$linhas = New-Object System.Collections.Generic.List[object]
$presos = New-Object System.Collections.Generic.List[object]

foreach ($f in $arquivos) {
    $null = $f.Name -match '^(\w+)-(\d+)-(\d+)\.log$'
    $prov = $Matches[1]; $tarefaId = [int]$Matches[2]
    $t = [ordered]@{
        Arquivo = $f.Name; Provedor = $prov; Tarefa = $tarefaId; Dia = $f.LastWriteTime.ToString("yyyy-MM-dd")
        Projeto = "?"; Modelo = "padrão"; Linha = 0; Erro = ""; ResultMs = $null; Host = $false
    }
    $soltos = @{}       # tool_use_id -> $true
    $avisados = @{}     # tool_use_id -> $true
    $atualizados = @{}  # tool_use_id -> status do task_updated
    $taskIds = @{}      # task_id -> tool_use_id

    foreach ($l in [IO.File]::ReadLines($f.FullName)) {
        # "<data> <rótulo> <texto>"
        $p1 = $l.IndexOf(' '); if ($p1 -lt 0) { continue }
        $p2 = $l.IndexOf(' ', $p1 + 1); if ($p2 -lt 0) { continue }
        $rotulo = $l.Substring($p1 + 1, $p2 - $p1 - 1)
        $texto = $l.Substring($p2 + 1)
        switch ($rotulo) {
            "cmd" {
                $t.Linha = $texto.Length
                if ($texto -match ' --model (\S+)') { $t.Modelo = $Matches[1] }
                $pos = @([regex]::Matches($texto, $regexOpcao))
                $partes = @{}
                for ($i = 0; $i -lt $pos.Count; $i++) {
                    $fim = if ($i + 1 -lt $pos.Count) { $pos[$i + 1].Index } else { $texto.Length }
                    $nome = $pos[$i].Value
                    $tam = $fim - $pos[$i].Index
                    if ($partes.ContainsKey($nome)) { $partes[$nome] += $tam } else { $partes[$nome] = $tam }
                }
                $inicio = if ($pos.Count) { $pos[0].Index } else { $texto.Length }
                $partes["(programa e demais)"] = $inicio
                $linhas.Add([pscustomobject]@{ Arquivo = $f.Name; Provedor = $prov; Total = $texto.Length; Partes = $partes })
            }
            "meta" {
                if ($texto -match 'cwd=(.+)$') { $t.Projeto = Split-Path -Leaf $Matches[1].Trim() }
                if ($texto -like 'host reaproveitado*') { $t.Host = $true }
            }
            "err" {
                if (-not $t.Erro -and $texto -match '206|muito grande|too long|n.o foi poss.vel|failed|erro') {
                    $t.Erro = ($texto -replace '\s+', ' ').Substring(0, [Math]::Min(120, $texto.Length))
                }
            }
            "lat" {
                if ($texto -match '^result_ms=(\d+)') { $t.ResultMs = [long]$Matches[1] }
            }
            default {
                if ($rotulo -notlike "out*") { continue }
                if ($texto -like '*"async_launched"*' -and $texto -match '"tool_use_id":"([^"]+)"') { $soltos[$Matches[1]] = $true }
                elseif ($texto -like '*"subtype":"task_started"*' -and $texto -match '"task_id":"([^"]+)"') {
                    $tid = $Matches[1]
                    if ($texto -match '"tool_use_id":"([^"]+)"') { $taskIds[$tid] = $Matches[1] }
                }
                elseif ($texto -like '*"subtype":"task_updated"*' -and $texto -match '"task_id":"([^"]+)"') {
                    $tid = $Matches[1]
                    if ($texto -match '"status":"([^"]+)"' -and $taskIds.ContainsKey($tid)) { $atualizados[$taskIds[$tid]] = $Matches[1] }
                }
                elseif ($texto -like '*"subtype":"task_notification"*' -and $texto -match '"tool_use_id":"([^"]+)"') { $avisados[$Matches[1]] = $true }
            }
        }
    }
    foreach ($id in $soltos.Keys) {
        if (-not $avisados.ContainsKey($id)) {
            $st = if ($atualizados.ContainsKey($id)) { $atualizados[$id] } else { "(sem task_updated neste arquivo)" }
            $presos.Add([pscustomobject]@{ Tarefa = $tarefaId; Arquivo = $f.Name; Subagente = $id; TaskUpdated = $st })
        }
    }
    $turnos.Add([pscustomobject]$t)
}

# ---------------------------------------------------------------------------
Titulo "1. Linha de comando (erro 206)"
if ($linhas.Count -eq 0) {
    Diga "Nenhuma linha 'cmd' no período (turnos que reaproveitaram o host não abrem processo)."
} else {
    $maior = $linhas | Sort-Object Total -Descending | Select-Object -First 1
    $acima = @($linhas | Where-Object { $_.Total -gt 32767 })
    $perto = @($linhas | Where-Object { $_.Total -gt 24000 -and $_.Total -le 32767 })
    Diga ("Processos abertos: {0}; maior linha: {1} caracteres ({2})" -f (Num $linhas.Count), (Num $maior.Total), $maior.Arquivo)
    Diga ("Acima de 32.767 (falha 206): {0}; entre 24.000 e 32.767 (no limite): {1}" -f $acima.Count, $perto.Count)
    Diga ""
    Diga "Composição da maior linha:"
    foreach ($k in ($maior.Partes.GetEnumerator() | Sort-Object Value -Descending)) {
        Diga ("  {0,-28} {1,8}" -f $k.Key, (Num $k.Value))
    }
    Diga ""
    Diga "Maiores linhas por arquivo:"
    foreach ($x in ($linhas | Sort-Object Total -Descending | Select-Object -First 8)) {
        Diga ("  {0,-40} {1,8}" -f $x.Arquivo, (Num $x.Total))
    }
}
$com206 = @($turnos | Where-Object { $_.Erro -match '206|muito grande' })
if ($com206.Count) {
    Diga ""
    Diga ("Turnos com erro 206 no log: {0} (tarefas {1})" -f $com206.Count, (($com206.Tarefa | Sort-Object -Unique) -join ", "))
}

# ---------------------------------------------------------------------------
Titulo "2. Subagentes soltos sem aviso de fim"
if ($presos.Count -eq 0) {
    Diga "Nenhum: todo subagente em segundo plano recebeu task_notification."
} else {
    Diga "Cada linha é um subagente que a tela pode ter deixado em 'em segundo plano'."
    Diga "TaskUpdated = status final que a CLI mandou sem o aviso (a correção nova fecha por ele)."
    foreach ($p in $presos) {
        Diga ("  tarefa {0,-5} {1,-34} {2}" -f $p.Tarefa, $p.Subagente, $p.TaskUpdated)
    }
    Diga "Obs.: o aviso pode cair no log do turno seguinte da mesma tarefa; confira com -Tarefa <n>."
}

# ---------------------------------------------------------------------------
Titulo "3. Como você usa o Argus"
Diga ("Turnos: {0} em {1} conversas" -f (Num $turnos.Count), (Num @($turnos.Tarefa | Sort-Object -Unique).Count))
Diga ""
Diga "Por projeto (turnos):"
foreach ($g in ($turnos | Group-Object Projeto | Sort-Object Count -Descending | Select-Object -First 12)) {
    Diga ("  {0,-40} {1,6}" -f $g.Name, (Num $g.Count))
}
Diga ""
Diga "Por provedor e modelo:"
foreach ($g in ($turnos | Group-Object Provedor, Modelo | Sort-Object Count -Descending)) {
    Diga ("  {0,-40} {1,6}" -f $g.Name, (Num $g.Count))
}
Diga ""
Diga "Por dia:"
foreach ($g in ($turnos | Group-Object Dia | Sort-Object Name)) {
    Diga ("  {0}  {1,5}  {2}" -f $g.Name, (Num $g.Count), ("#" * [Math]::Min(60, $g.Count)))
}
$tempos = @($turnos | Where-Object { $_.ResultMs } | ForEach-Object { $_.ResultMs })
if ($tempos.Count) {
    $ord = $tempos | Sort-Object
    Diga ""
    Diga ("Duração do turno: mediana {0} s, 90% até {1} s, maior {2} min" -f `
        [Math]::Round($ord[[int]($ord.Count / 2)] / 1000), [Math]::Round($ord[[Math]::Min($ord.Count - 1, [int]($ord.Count * 0.9))] / 1000), [Math]::Round($ord[-1] / 60000))
}
$reuso = @($turnos | Where-Object { $_.Host }).Count
Diga ("Turnos que reaproveitaram o processo da conversa: {0} de {1}" -f (Num $reuso), (Num $turnos.Count))
$falhas = @($turnos | Where-Object { $_.Erro })
Diga ""
Diga ("Turnos com erro no log: {0}" -f $falhas.Count)
foreach ($g in ($falhas | Group-Object Erro | Sort-Object Count -Descending | Select-Object -First 8)) {
    Diga ("  {0,4}x  {1}" -f $g.Count, $g.Name)
}

$saida | Set-Content -LiteralPath $relatorio -Encoding UTF8
Write-Host ""
Write-Host "Relatório salvo em: $relatorio"

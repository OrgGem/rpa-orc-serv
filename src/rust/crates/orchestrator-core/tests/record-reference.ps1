# Capture the public job enums, validators and stop decisions from a local 23.4 installation.
param(
    [string]$Installation = 'C:/Program Files (x86)/UiPath/Orchestrator',
    [string]$OutputFile = (Join-Path $PSScriptRoot 'reference-23.4.json')
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath $Installation).Path
$context = [Runtime.Loader.AssemblyLoadContext]::new('orchestrator-contracts')
$context.add_Resolving({
    param($loader, $name)
    $file = Join-Path $root ($name.Name + '.dll')
    if ([IO.File]::Exists($file)) { return $loader.LoadFromAssemblyPath($file) }
    return $null
}.GetNewClosure())
$contracts = $context.LoadFromAssemblyPath((Join-Path $root 'UiPath.Orchestrator.DataContracts.dll'))
$core = $context.LoadFromAssemblyPath((Join-Path $root 'UiPath.Orchestrator.Core.dll'))
$app = $context.LoadFromAssemblyPath((Join-Path $root 'UiPath.Orchestrator.Application.dll'))
if ($core.GetName().Version.ToString() -ne '23.4.0.0') { throw 'Expected Orchestrator 23.4.0.' }
$stateType = $contracts.GetType('UiPath.Orchestrator.DataContracts.JobState', $true)
$strategyType = $contracts.GetType('UiPath.Orchestrator.DataContracts.StopStrategy', $true)
$states = $core.GetType('UiPath.Orchestrator.Core.Extensions.JobStateExtensions', $true)
$strategies = $core.GetType('UiPath.Orchestrator.Core.Extensions.StopStrategyExtensions', $true)
$priority = $core.GetType('UiPath.Orchestrator.Core.Extensions.JobPriorityExtensions', $true)
$manager = $core.GetType('UiPath.Orchestrator.Core.Services.JobsManager', $true)
$flags = [Reflection.BindingFlags]'Static,Public,NonPublic'
$canStop = $manager.GetMethod('CanStopJob', $flags)
$immediate = $states.GetProperty('StoppableStates', $flags).GetValue($null)
$records = foreach ($state in [enum]::GetValues($stateType)) {
    $classifications = foreach ($property in 'IsCanceling','IsExecuting','IsFinal','IsRunnable','IsUncompleted') {
        $states.GetMethod($property, $flags).Invoke($null, [object[]]@($state))
    }
    $stop = foreach ($strategy in [enum]::GetValues($strategyType)) {
        foreach ($force in $false,$true) {
            $allowed = $strategies.GetMethod('GetStoppableStates', $flags).Invoke($null, [object[]]@($strategy, $force))
            if (!$force -and ($canStop.Invoke($null,[object[]]@($state,$strategy,$false)) -ne ($state -in $allowed))) {
                throw 'JobsManager and strategy eligibility differed.'
            }
            foreach ($fault in $false,$true) {
                $next = $null
                if ($state -in $allowed) {
                    if ($state -in $immediate) { $next = if ($fault) { 'Faulted' } else { 'Stopped' } }
                    else { $next = $strategies.GetMethod('GetCancelingState',$flags).Invoke($null,[object[]]@($strategy,$force,$fault)).ToString() }
                }
                # Eligibility and canceling state come from the DLL. SQL's immediate completion
                # branch is separately checked by the SQL integration test.
                [ordered]@{strategy=$strategy.ToString();force=$force;fault=$fault;next=$next}
            }
        }
    }
    [ordered]@{state=$state.ToString();number=[int]$state;flags=$classifications;stop=$stop}
}
$specifics = foreach ($value in @($null,[int]::MinValue,0,1,24,25,26,44,45,46,64,65,66,100,[int]::MaxValue)) {
    $band = $priority.GetMethod('GetPriorityFromSpecificValue',$flags).Invoke($null,[object[]](,$value))
    [ordered]@{value=$value;priority=$band.ToString();defaultValue=$priority.GetMethod('ToSpecificPriorityValue',$flags).Invoke($null,[object[]]@($band))}
}
$startType = $app.GetType('UiPath.Orchestrator.Application.Dto.Jobs.StartProcessDto', $true)
$start = [Activator]::CreateInstance($startType)
$strategyProperty = $startType.GetProperty('Strategy')
$strategyProperty.SetValue($start, [enum]::Parse($strategyProperty.PropertyType, 'ModernJobsCount'))
$startType.GetProperty('ReleaseKey').SetValue($start, '00000000-0000-4000-8000-000000000031')
$starts = foreach ($count in -1,0,1,2,10,9999,10000,10001) {
    $startType.GetProperty('JobsCount').SetValue($start,[int]$count)
    $errors = @($startType.GetMethod('Validate').Invoke($start,[object[]](,$null)))
    [ordered]@{count=$count;valid=($errors.Count -eq 0)}
}
$record = [ordered]@{
    assembly=$core.GetName().FullName
    sha256=(Get-FileHash -Algorithm SHA256 -LiteralPath $core.Location).Hash.ToLowerInvariant()
    states=$records;priorities=$specifics;starts=$starts
}
[IO.File]::WriteAllText($OutputFile, ($record | ConvertTo-Json -Depth 8 -Compress) + [Environment]::NewLine)

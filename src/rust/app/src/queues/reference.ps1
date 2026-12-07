param(
    [string]$Installation = 'C:/Program Files (x86)/UiPath/Orchestrator'
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath $Installation).Path
$context = [Runtime.Loader.AssemblyLoadContext]::new('queue-contract')
$context.add_Resolving({
    param($loader,$name)
    $path = [IO.Path]::Combine($root, $name.Name + '.dll')
    if ([IO.File]::Exists($path)) { return $loader.LoadFromAssemblyPath($path) }
    return $null
}.GetNewClosure())
$app = $context.LoadFromAssemblyPath([IO.Path]::Combine($root,'UiPath.Orchestrator.Application.dll'))
if ($app.GetName().Version.ToString() -ne '23.4.0.0') { throw 'This oracle targets the 23.4 assemblies.' }
$core = $context.LoadFromAssemblyName('UiPath.Orchestrator.Core')
$contracts = $context.LoadFromAssemblyName('UiPath.Orchestrator.DataContracts')
$opt = $context.LoadFromAssemblyName('Microsoft.Extensions.Options')
$flags = [Reflection.BindingFlags]'Public,NonPublic,Instance'
$dataType = $app.GetType('UiPath.Orchestrator.Application.Dto.Queues.QueueItemDataDto',$true)
$getData = $dataType.GetMethod('get_SpecificData',$flags)
$originalValidator = $app.GetType('UiPath.Orchestrator.Application.Validation.QueueItemDataDtoValidator',$true)
$settingsType = $core.GetType('UiPath.Orchestrator.Core.Services.Queues.QueueOptions',$true)
$settings = [Activator]::CreateInstance($settingsType)
$settings.MaxQueueItemSpecificDataSizeInKiloBytes = 1
$wrapperType = $opt.GetType('Microsoft.Extensions.Options.OptionsWrapper' + [char]96 + '1',$true).MakeGenericType($settingsType)
$wrapper = [Activator]::CreateInstance($wrapperType,[object[]]@($settings))
$validator = [Activator]::CreateInstance($originalValidator,[object[]]@($wrapper))
$validate = $originalValidator.GetMethod('ValidateCreateAsync',$flags)

function New-FixtureItem($properties) {
    $item = [Activator]::CreateInstance($dataType)
    if ($null -ne $properties) {
        $content = [Activator]::CreateInstance($dataType.GetProperty('SpecificContent').PropertyType)
        $dictionary = [Collections.Generic.Dictionary[string,object]]::new()
        foreach ($entry in $properties.GetEnumerator()) { $dictionary.Add($entry.Key,$entry.Value) }
        $content.DynamicProperties = $dictionary
        $item.SpecificContent = $content
    }
    return $item
}
function Get-ValidationCode($item) {
    try {
        $validate.Invoke($validator,[object[]]@($item)).GetAwaiter().GetResult() | Out-Null
        return 0
    } catch {
        $failure = $_.Exception.GetBaseException()
        $code = $failure.GetType().GetProperties() | Where-Object { $_.Name -eq 'Code' -and $_.PropertyType -eq [int] } | Select-Object -First 1
        if ($null -eq $code) { throw }
        return $code.GetValue($failure)
    }
}
function Assert-Equal($actual,$expected) {
    if ($actual -cne $expected) { throw "Expected [$expected], received [$actual]." }
}

$empty = New-FixtureItem $null
Assert-Equal ($empty.Priority.ToString()) 'High'
Assert-Equal ($getData.Invoke($empty,@())) 'null'
Assert-Equal ($getData.Invoke((New-FixtureItem @{}),@())) '{"DynamicProperties":{}}'
$withContent = New-FixtureItem ([ordered]@{z=[string][char]0x2028; a=4})
Assert-Equal ($getData.Invoke($withContent,@())) '{"DynamicProperties":{"z":"\u2028","a":4}}'
Assert-Equal (Get-ValidationCode $withContent) 0
foreach ($key in 'a.b','a:b','a@b') { Assert-Equal (Get-ValidationCode (New-FixtureItem @{$key=$true})) 1000 }
Assert-Equal (Get-ValidationCode (New-FixtureItem @{'a,b'=$true})) 0
$prefixLength = '{"DynamicProperties":{"x":""}}'.Length
Assert-Equal (Get-ValidationCode (New-FixtureItem @{x='a'*(511-$prefixLength)})) 0
Assert-Equal (Get-ValidationCode (New-FixtureItem @{x='a'*(512-$prefixLength)})) 1865
$range = [Activator]::CreateInstance($core.GetType('UiPath.Orchestrator.Core.Model.SqlDateRangeAttribute',$true))
Assert-Equal ($range.IsValid([DateTime]::Parse('1753-01-01T00:00:00'))) $true
Assert-Equal ($range.IsValid([DateTime]::Parse('9999-12-31T23:59:59'))) $true
Assert-Equal ($range.IsValid([DateTime]::Parse('9999-12-31T23:59:59.001'))) $false
$priority = $contracts.GetType('UiPath.Orchestrator.DataContracts.Queues.Priority',$true)
$processing = $contracts.GetType('UiPath.Orchestrator.DataContracts.Queues.ProcessingStatus',$true)
$review = $contracts.GetType('UiPath.Orchestrator.DataContracts.Queues.ReviewStatus',$true)
$action = $contracts.GetType('UiPath.Orchestrator.DataContracts.QueueItemAction',$true)
Assert-Equal ([string]::Join(',', [Enum]::GetNames($priority))) 'High,Normal,Low'
Assert-Equal ([string]::Join(',', [Enum]::GetNames($processing))) 'New,InProgress,Failed,Successful,Abandoned,Retried,Deleted'
Assert-Equal ([string]::Join(',', [Enum]::GetNames($review))) 'None,InReview,Verified,Retried'
Assert-Equal ([int][Enum]::Parse($action,'Create')) 1
Write-Output 'UiPath 23.4 queue defaults, JSON representation, validator, date range and state enums matched.'

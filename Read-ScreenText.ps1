$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)

function Await-WinRT($Operation, [Type] $ResultType) {
    $task = $asTask.MakeGenericMethod($ResultType).Invoke($null, @($Operation))
    $task.GetAwaiter().GetResult()
}

$inputBytes = $null
$stream = $null
$bitmap = $null
try {
    Add-Type -AssemblyName System.Runtime.WindowsRuntime
    $null = [Windows.Storage.Streams.IRandomAccessStream, Windows.Storage.Streams, ContentType=WindowsRuntime]
    $null = [Windows.Graphics.Imaging.BitmapDecoder, Windows.Graphics.Imaging, ContentType=WindowsRuntime]
    $null = [Windows.Graphics.Imaging.SoftwareBitmap, Windows.Graphics.Imaging, ContentType=WindowsRuntime]
    $null = [Windows.Graphics.Imaging.BitmapTransform, Windows.Graphics.Imaging, ContentType=WindowsRuntime]
    $null = [Windows.Media.Ocr.OcrEngine, Windows.Media.Ocr, ContentType=WindowsRuntime]
    $null = [Windows.Media.Ocr.OcrResult, Windows.Media.Ocr, ContentType=WindowsRuntime]
    $asTask = [System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
        $_.Name -eq 'AsTask' -and $_.IsGenericMethodDefinition -and
        $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq ('IAsyncOperation' + [char]96 + '1')
    } | Select-Object -First 1

    $inputBytes = [IO.MemoryStream]::new()
    [Console]::OpenStandardInput().CopyTo($inputBytes)
    $inputBytes.Position = 0

    $engine = [Windows.Media.Ocr.OcrEngine]::TryCreateFromUserProfileLanguages()
    if ($null -eq $engine) {
        $payload = @{ error = 'No Windows OCR language was found. Install an OCR language in Windows Settings or use Copied text mode.' }
    } else {
        $stream = [System.IO.WindowsRuntimeStreamExtensions]::AsRandomAccessStream($inputBytes)
        $decoder = Await-WinRT ([Windows.Graphics.Imaging.BitmapDecoder]::CreateAsync($stream)) ([Windows.Graphics.Imaging.BitmapDecoder])
        $transform = [Windows.Graphics.Imaging.BitmapTransform]::new()
        $max = [Windows.Media.Ocr.OcrEngine]::MaxImageDimension
        $scale = [Math]::Min(1, $max / [Math]::Max($decoder.PixelWidth, $decoder.PixelHeight))
        if ($scale -lt 1) {
            $transform.ScaledWidth = [uint32] [Math]::Max(1, [Math]::Floor($decoder.PixelWidth * $scale))
            $transform.ScaledHeight = [uint32] [Math]::Max(1, [Math]::Floor($decoder.PixelHeight * $scale))
        }
        $operation = $decoder.GetSoftwareBitmapAsync('Bgra8', 'Ignore', $transform, 'IgnoreExifOrientation', 'DoNotColorManage')
        $bitmap = Await-WinRT $operation ([Windows.Graphics.Imaging.SoftwareBitmap])
        $ocr = Await-WinRT ($engine.RecognizeAsync($bitmap)) ([Windows.Media.Ocr.OcrResult])
        $payload = @{ text = ($ocr.Lines | ForEach-Object { $_.Text }) -join [char]10 }
    }
} catch {
    $payload = @{ error = 'Windows could not read the capture. Try a smaller area with larger text, or use Copied text mode.' }
    [Console]::Error.WriteLine($_.Exception.ToString())
} finally {
    if ($null -ne $bitmap) { $bitmap.Dispose() }
    if ($null -ne $stream) { $stream.Dispose() }
    if ($null -ne $inputBytes) { $inputBytes.Dispose() }
}
[Console]::WriteLine(($payload | ConvertTo-Json -Compress))

param(
  [Parameter(Mandatory = $true)][string]$Dir,
  [string]$Filter = "*.docx"
)
$w = New-Object -ComObject Word.Application
$w.Visible = $false
try {
  Get-ChildItem -Path $Dir -Filter $Filter | ForEach-Object {
    $dst = [System.IO.Path]::ChangeExtension($_.FullName, ".pdf")
    $doc = $w.Documents.Open($_.FullName, $false, $true)
    $doc.SaveAs2($dst, 17)
    $doc.Close($false)
    Write-Output "Converted: $($_.Name)"
  }
} finally {
  $w.Quit()
}

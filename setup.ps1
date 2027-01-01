Add-Type -AssemblyName System.Windows.Forms, System.Drawing
[System.Windows.Forms.Application]::EnableVisualStyles()

$exe = Join-Path $env:ProgramFiles 'EonaCat.Gaming\EonaCat.Gaming.exe'
$dark = [System.Drawing.Color]::FromArgb(20, 24, 32)
$green = [System.Drawing.Color]::FromArgb(90, 255, 136)
$palette = Join-Path $PSScriptRoot 'palette.txt'
if (Test-Path $palette) {
    $c = @(Get-Content $palette | ForEach-Object { $r, $g, $b = [int[]]($_ -split ','); [System.Drawing.Color]::FromArgb($r, $g, $b) })
    $green, $dark = $c
}

$form = New-Object System.Windows.Forms.Form -Property @{
    Text = 'EonaCat.Gaming Setup'; ClientSize = '420,250'; BackColor = $dark
    ForeColor = 'White'; StartPosition = 'CenterScreen'; FormBorderStyle = 'FixedSingle'
    MaximizeBox = $false; Font = 'Segoe UI, 10'
}

if (Test-Path $exe) { $form.Icon = [System.Drawing.Icon]::ExtractAssociatedIcon($exe) }

function Add-Label($text, $y, $font, $color) {
    $label = New-Object System.Windows.Forms.Label -Property @{
        Text = $text; Location = "24,$y"; Size = '372,40'; Font = $font; ForeColor = $color
    }
    $form.Controls.Add($label)
    $label
}

function Add-Button($text, $x, $back, $fore, $script) {
    $button = New-Object System.Windows.Forms.Button -Property @{
        Text = $text; Location = "$x,170"; Size = '178,48'; FlatStyle = 'Flat'
        BackColor = $back; ForeColor = $fore; Font = 'Segoe UI Semibold, 11'
    }
    $button.FlatAppearance.BorderSize = 0
    $button.Add_Click($script)
    $form.Controls.Add($button)
    $button
}

function Update-Status {
    $installed = Test-Path $exe
    $status.Text = if ($installed) { 'Status: installed' } else { 'Status: not installed' }
    $install.Text = if ($installed) { 'Reinstall' } else { 'Install' }
    $uninstall.Enabled = $installed
}

# Runs one of the batch files in its own window, so you can follow its progress
function Invoke-Step($file) {
    $form.Enabled = $false
    try { Start-Process -FilePath (Join-Path $PSScriptRoot $file) -Wait }
    catch { [System.Windows.Forms.MessageBox]::Show("$_", 'EonaCat.Gaming') | Out-Null }
    $form.Enabled = $true
    Update-Status
}

$null = Add-Label 'EonaCat.Gaming' 18 'Segoe UI, 20, style=Bold' $green
$null = Add-Label 'Automatic game boost and FPS overlay (Alt+F12)' 68 'Segoe UI, 10' 'Silver'
$status = Add-Label '' 118 'Segoe UI, 10' 'White'
$install = Add-Button 'Install' 24 $green $dark { Invoke-Step 'install.bat' }
$uninstall = Add-Button 'Uninstall' 218 ([System.Drawing.Color]::FromArgb(52, 58, 72)) 'White' { Invoke-Step 'uninstall.bat' }

Update-Status
[void]$form.ShowDialog()

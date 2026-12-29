param(
    [string]$OutFile = "$env:TEMP\typetest.txt",
    [int]$Seconds = 8
)
# A focused text box that dumps whatever it received after N seconds.
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing

$script:outFile = $OutFile
$script:box = New-Object System.Windows.Forms.TextBox
$script:box.Multiline = $true
$script:box.Dock = "Fill"
$script:box.Font = New-Object System.Drawing.Font("Consolas", 12)

$script:form = New-Object System.Windows.Forms.Form
$script:form.Text = "ark type test"
$script:form.Width = 520
$script:form.Height = 220
$script:form.TopMost = $true
$script:form.Controls.Add($script:box)

$script:timer = New-Object System.Windows.Forms.Timer
$script:timer.Interval = $Seconds * 1000
$script:timer.Add_Tick({
    Set-Content -Path $script:outFile -Value $script:box.Text -NoNewline
    $script:timer.Stop()
    $script:form.Close()
})

$script:form.Add_Shown({
    $script:form.Activate()
    $script:box.Focus()
    $script:timer.Start()
})

[System.Windows.Forms.Application]::Run($script:form)

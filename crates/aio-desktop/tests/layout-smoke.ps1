param([Parameter(Mandatory=$true)][string]$Executable)
$ErrorActionPreference = 'Stop'
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class AioLayoutSmoke {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern IntPtr GetWindowLongPtrW(IntPtr hwnd, int index);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hwnd, out Rect rect);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")] static extern bool PostThreadMessage(uint thread, uint message, UIntPtr w, IntPtr l);
    public delegate bool EnumWindow(IntPtr hwnd, IntPtr data);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumWindow callback, IntPtr data);
    public static uint Owner(IntPtr hwnd) { uint pid; GetWindowThreadProcessId(hwnd, out pid); return pid; }
    public static IntPtr AppWindow(uint pid) {
        IntPtr result = IntPtr.Zero;
        EnumWindows(delegate(IntPtr hwnd, IntPtr unused) {
            Rect rect;
            if (Owner(hwnd) == pid && IsWindowVisible(hwnd) && GetClientRect(hwnd, out rect)
                && rect.Right - rect.Left > 100 && rect.Bottom - rect.Top > 100) {
                result = hwnd; return false;
            }
            return true;
        }, IntPtr.Zero);
        return result;
    }
    public static bool QuitDemo(IntPtr hwnd, uint expectedPid) {
        uint pid; uint thread = GetWindowThreadProcessId(hwnd, out pid);
        return pid == expectedPid && PostThreadMessage(thread, 0x12, UIntPtr.Zero, IntPtr.Zero);
    }
}
'@
$app = Start-Process -FilePath (Resolve-Path -LiteralPath $Executable) -ArgumentList '--demo' -PassThru
$window = [IntPtr]::Zero
try {
    Write-Output ('Yalnız test demo PID: ' + $app.Id)
    $deadline = [DateTime]::UtcNow.AddSeconds(15)
    do {
        $app.Refresh()
        if ($app.HasExited) { throw 'Demo süreci pencere açılmadan kapandı.' }
        $window = [AioLayoutSmoke]::AppWindow($app.Id)
        if ($window -ne [IntPtr]::Zero -and [AioLayoutSmoke]::IsWindowVisible($window)) { break }
        Start-Sleep -Milliseconds 100
    } while ([DateTime]::UtcNow -lt $deadline)
    if ($window -eq [IntPtr]::Zero -or [AioLayoutSmoke]::Owner($window) -ne $app.Id) {
        throw 'Test sürecine ait görünür pencere bulunamadı.'
    }
    # Rune pencere seçeneklerini ilk native frame sonrasında da güncelleyebilir.
    Start-Sleep -Milliseconds 700
    if ([AioLayoutSmoke]::Owner($window) -ne $app.Id) { throw 'Test penceresi artık kullanılamıyor.' }
    $style = [AioLayoutSmoke]::GetWindowLongPtrW($window, -16).ToInt64()
    if (($style -band 0x000B0000) -ne 0) { throw ('Native başlık düğmeleri hâlen etkin: ' + $style) }
    $rect = New-Object AioLayoutSmoke+Rect
    if (-not [AioLayoutSmoke]::GetClientRect($window, [ref]$rect)) { throw 'İstemci alanı okunamadı.' }
    $dpi = [AioLayoutSmoke]::GetDpiForWindow($window)
    if ($dpi -eq 0) { throw 'Test penceresinin DPI değeri okunamadı.' }
    $width = ($rect.Right - $rect.Left) * 96.0 / $dpi
    $height = ($rect.Bottom - $rect.Top) * 96.0 / $dpi
    if ([Math]::Abs($width - 620) -gt 1 -or [Math]::Abs($height - 640) -gt 1) {
        throw ('Beklenmeyen panel boyutu: ' + $width + ' × ' + $height)
    }
    Write-Output 'Native pencere: görünür 620×640 panel; sistem menüsü, küçültme ve büyütme düğmeleri kapalı.'
    Add-Type -AssemblyName UIAutomationClient
    Add-Type -AssemblyName UIAutomationTypes
    function Find-TestElement([string]$Label) {
        $deadline = [DateTime]::UtcNow.AddSeconds(12)
        do {
            $app.Refresh()
            if ($app.HasExited -or [AioLayoutSmoke]::Owner($window) -ne $app.Id) { throw 'Test penceresi artık kullanılamıyor.' }
            $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
            if ($root.Current.ProcessId -eq $app.Id) {
                $condition = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::NameProperty, $Label)
                $element = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
                if ($null -ne $element) { return $element }
            }
            Start-Sleep -Milliseconds 80
        } while ([DateTime]::UtcNow -lt $deadline)
        throw ('Öğe bulunamadı: ' + $Label)
    }
    function Invoke-TestElement([string]$Label) {
        $element = Find-TestElement $Label
        $pattern = $null
        if ($element.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$pattern)) { $pattern.Invoke(); return }
        if ($element.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$pattern)) { $pattern.Toggle(); return }
        throw ('Öğe etkinleştirilemiyor: ' + $Label)
    }
    Invoke-TestElement 'Stüdyo hesap ayrıntılarını aç'
    $switch = Find-TestElement 'Bu hesaba geç'
    $refresh = Find-TestElement 'Kotayı oku'
    $title = Find-TestElement 'Stüdyo'
    $identity = Find-TestElement 'studio@example.com'
    $outer = [System.Windows.Automation.AutomationElement]::FromHandle($window).Current.BoundingRectangle
    foreach ($element in @($switch, $refresh, $title, $identity)) {
        $bounds = $element.Current.BoundingRectangle
        if ($bounds.Width -le 0 -or $bounds.Height -le 0 -or $element.Current.IsOffscreen -or
            $bounds.Left -lt $outer.Left - 1 -or $bounds.Top -lt $outer.Top - 1 -or
            $bounds.Right -gt $outer.Right + 1 -or $bounds.Bottom -gt $outer.Bottom + 1) {
            throw ('Görünmeyen veya taşan öğe: ' + $element.Current.Name)
        }
    }
    $a = $switch.Current.BoundingRectangle
    $b = $refresh.Current.BoundingRectangle
    $c = $title.Current.BoundingRectangle
    $d = $identity.Current.BoundingRectangle
    if ($a.Right -gt $b.Left + 1 -or $d.Bottom -gt $a.Top -or $c.Bottom -gt $d.Top + 1) {
        throw 'Hesap kimliği ve eylemler çakışıyor.'
    }
    Invoke-TestElement 'Bu hesaba geç'
    [void](Find-TestElement "'Stüdyo' hesabına geçilecek.")
    Write-Output 'Native UI Automation: hesap seçimi, çakışmasız kimlik/eylem alanları ve doğru profil onayı doğrulandı.'
} finally {
    $app.Refresh()
    if (-not $app.HasExited) {
        if ($window -ne [IntPtr]::Zero) { [void][AioLayoutSmoke]::QuitDemo($window, $app.Id) }
        if (-not $app.WaitForExit(5000)) { $app.Kill(); $app.WaitForExit() }
    }
    Write-Output 'Yalnız testin demo süreci kapatıldı; gerçek hesap ve Antigravity süreçlerine erişilmedi.'
}

# Sorcar PowerShell shell integration bootstrap (passed via -NoExit -Command).
# Comments are stripped and lines compacted before passing to -Command.
if ($env:SORCAR_CLI_BIN_DIR) {
    $sep = [System.IO.Path]::PathSeparator;
    $entries = @();
    if ($env:Path) { $entries = $env:Path.Split($sep) | Where-Object { $_ -and $_ -ne $env:SORCAR_CLI_BIN_DIR } };
    $env:Path = (@($env:SORCAR_CLI_BIN_DIR) + $entries) -join $sep;
};
if ($ExecutionContext.SessionState.LanguageMode -eq 'FullLanguage') {
    try {
        [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new();
        [Console]::InputEncoding = [System.Text.UTF8Encoding]::new();
        $OutputEncoding = [Console]::OutputEncoding;
    } catch {};
    $Global:__SorcarPromptState = @{
        OriginalPrompt = $function:prompt;
        ReadyEmitted = $false;
        Esc = [char]27;
        Bel = [char]7;
    };
    function Global:prompt {
        $ok = $global:?;
        $code = $global:LASTEXITCODE;
        $out = '';
        if ($PWD.Provider.Name -eq 'FileSystem') {
            $p = $PWD.ProviderPath;
            if ([System.IO.Path]::DirectorySeparatorChar -eq [char]92) {
                $p = $p.Replace([char]92, [char]47);
                $p = $p -replace '^//[?.]/UNC/', '//' -replace '^//[?.]/(?=[A-Za-z]:/)', '';
            };
            if ($p -match '^[A-Za-z]:/') { $p = '/' + $p };
            $parts = $p.Split('/') | ForEach-Object { if ($_ -match '^[A-Za-z]:$') { $_ } else { [System.Uri]::EscapeDataString($_) } };
            $p = $parts -join '/';
            $out += "$($Global:__SorcarPromptState.Esc)]7;file://$p$($Global:__SorcarPromptState.Bel)";
        };
        if (-not $Global:__SorcarPromptState.ReadyEmitted) {
            $Global:__SorcarPromptState.ReadyEmitted = $true;
            $out += "$($Global:__SorcarPromptState.Esc)]777;sorcar-shell-ready$($Global:__SorcarPromptState.Bel)";
        };
        if (-not $ok) { Write-Error 'failure' -ErrorAction SilentlyContinue };
        $global:LASTEXITCODE = $code;
        if ($null -ne $Global:__SorcarPromptState.OriginalPrompt) {
            $out += & $Global:__SorcarPromptState.OriginalPrompt;
        } else {
            $out += "PS $($executionContext.SessionState.Path.CurrentLocation)$('>' * ($nestedPromptLevel + 1)) ";
        };
        $out;
    };
}

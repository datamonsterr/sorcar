# Sorcar fish shell integration script (loaded via --init-command).

function __sorcar_restore_cli_path
    if set -q SORCAR_CLI_BIN_DIR; and test -n "$SORCAR_CLI_BIN_DIR"
        if not set -q PATH[1]; or test "x$PATH[1]" != "x$SORCAR_CLI_BIN_DIR"
            set -l _sorcar_rest
            for _sorcar_entry in $PATH
                if test "x$_sorcar_entry" != "x$SORCAR_CLI_BIN_DIR"
                    set -a _sorcar_rest "$_sorcar_entry"
                end
            end
            set -gx PATH "$SORCAR_CLI_BIN_DIR" $_sorcar_rest
        end
    end
end

__sorcar_restore_cli_path

function __sorcar_cwd_report --on-event fish_prompt
    if not set -q __sorcar_cwd_reported; or test "$PWD" != "$__sorcar_cwd_reported"
        set -g __sorcar_cwd_encoded (string escape --style=url -- "$PWD")
        set -g __sorcar_cwd_reported "$PWD"
    end
    builtin printf '\033]7;file://localhost%s\007' "$__sorcar_cwd_encoded"
end

function __sorcar_shell_ready --on-event fish_prompt
    functions -e __sorcar_shell_ready
    __sorcar_restore_cli_path
    builtin printf '\033]777;sorcar-shell-ready\007'
end

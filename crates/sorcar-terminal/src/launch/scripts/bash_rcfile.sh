# Sorcar bash shell integration wrapper (loaded via --rcfile).
# Sources the user's profile/rc chain, restores SORCAR_CLI_BIN_DIR on PATH,
# reports CWD via OSC 7 on every prompt, and emits the shell-ready marker once.

__sorcar_bash_login="${SORCAR_BASH_LOGIN:-}"
unset SORCAR_BASH_LOGIN

if [[ -n "$__sorcar_bash_login" ]]; then
  [[ -r /etc/profile ]] && source /etc/profile
  if [[ -r "$HOME/.bash_profile" ]]; then
    source "$HOME/.bash_profile"
  elif [[ -r "$HOME/.bash_login" ]]; then
    source "$HOME/.bash_login"
  elif [[ -r "$HOME/.profile" ]]; then
    source "$HOME/.profile"
  elif [[ -r "$HOME/.bashrc" ]]; then
    source "$HOME/.bashrc"
  fi
else
  [[ -r /etc/bash.bashrc ]] && source /etc/bash.bashrc
  [[ -r "$HOME/.bashrc" ]] && source "$HOME/.bashrc"
fi
unset __sorcar_bash_login

# Re-prepend bundled Sorcar CLI directory after user rc files may have rewritten PATH.
if [[ -n "${SORCAR_CLI_BIN_DIR:-}" ]]; then
  case "${PATH:-}" in
    "$SORCAR_CLI_BIN_DIR"|"$SORCAR_CLI_BIN_DIR":*) ;;
    *) export PATH="$SORCAR_CLI_BIN_DIR${PATH:+:$PATH}" ;;
  esac
fi

__sorcar_cwd_report() {
  if [[ -n "${MSYSTEM:-}" && -z "${WSL_DISTRO_NAME:-}" ]]; then
    case "$PWD" in /[A-Za-z]|/[A-Za-z]/*|//*) ;; *) return 0 ;; esac
  fi
  if [[ "$PWD" != "${__sorcar_cwd_reported-}" ]]; then
    __sorcar_cwd_reported=$PWD
    local LC_ALL=C __sorcar_e="" __sorcar_c __sorcar_i
    for (( __sorcar_i = 0; __sorcar_i < ${#PWD}; __sorcar_i++ )); do
      __sorcar_c=${PWD:__sorcar_i:1}
      case $__sorcar_c in
        [A-Za-z0-9/._~-]) __sorcar_e+=$__sorcar_c ;;
        *)
          builtin printf -v __sorcar_c '%d' "'$__sorcar_c"
          builtin printf -v __sorcar_c '%%%02X' $(( __sorcar_c & 255 ))
          __sorcar_e+=$__sorcar_c
          ;;
      esac
    done
    if [[ -n "${MSYSTEM:-}" && -z "${WSL_DISTRO_NAME:-}" && "$__sorcar_e" != //* ]]; then
      __sorcar_e="/${__sorcar_e:1:1}:/${__sorcar_e:3}"
    fi
    __sorcar_cwd_encoded=$__sorcar_e
  fi
  builtin printf '\033]7;file://localhost%s\007' "${__sorcar_cwd_encoded-}"
}

__sorcar_ready_ps1='\[\e]777;sorcar-shell-ready\a\]'
__sorcar_emit_ready_marker=1
__sorcar_restore_ready_ps1=""

__sorcar_precmd() {
  local __sorcar_exit=$?
  if [[ -n "${__sorcar_restore_ready_ps1:-}" ]]; then
    PS1="${PS1%"$__sorcar_ready_ps1"}"
    __sorcar_restore_ready_ps1=""
  fi
  __sorcar_cwd_report
  return "$__sorcar_exit"
}

__sorcar_epilogue() {
  local __sorcar_exit=$?
  # Readline renders PS1 after entering raw mode; emit ready marker once via PS1.
  if [[ -n "${__sorcar_emit_ready_marker:-}" ]]; then
    if [[ -n "${_ble_attached-}" ]]; then
      if [[ "${_ble_decode_bind_state:-none}" != none ]]; then
        builtin printf '\033]777;sorcar-shell-ready\007'
        __sorcar_emit_ready_marker=""
      fi
    else
      PS1="${PS1-}${__sorcar_ready_ps1}"
      __sorcar_restore_ready_ps1=1
      __sorcar_emit_ready_marker=""
    fi
  fi
  return "$__sorcar_exit"
}

__sorcar_install_prompt_command() {
  if (( BASH_VERSINFO[0] > 5 || (BASH_VERSINFO[0] == 5 && BASH_VERSINFO[1] >= 1) )); then
    case "$(declare -p PROMPT_COMMAND 2>/dev/null || true)" in
      "declare -a"*)
        PROMPT_COMMAND=("__sorcar_precmd" "${PROMPT_COMMAND[@]}" "__sorcar_epilogue")
        return 0
        ;;
    esac
  fi

  local __sorcar_existing="${PROMPT_COMMAND:-}"
  while [[ -n "$__sorcar_existing" ]]; do
    case "${__sorcar_existing: -1}" in
      ' '|$'\t'|$'\n'|';') __sorcar_existing="${__sorcar_existing%?}" ;;
      *) break ;;
    esac
  done

  if [[ -n "$__sorcar_existing" ]]; then
    PROMPT_COMMAND="__sorcar_precmd; ${__sorcar_existing}; __sorcar_epilogue"
  else
    PROMPT_COMMAND="__sorcar_precmd; __sorcar_epilogue"
  fi
}

__sorcar_install_prompt_command
unset -f __sorcar_install_prompt_command

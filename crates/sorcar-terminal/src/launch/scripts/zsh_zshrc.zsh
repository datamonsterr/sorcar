# Sorcar zsh startup wrapper (.zshrc).

if [[ -n "${SORCAR_USER_ZDOTDIR:-}" ]]; then
  builtin export ZDOTDIR="$SORCAR_USER_ZDOTDIR"
else
  builtin unset ZDOTDIR
fi

__sorcar_user_file="${ZDOTDIR:-$HOME}/.zshrc"
[[ -r "$__sorcar_user_file" ]] && builtin source -- "$__sorcar_user_file"
builtin unset __sorcar_user_file

__sorcar_restore_cli_path() {
  builtin emulate -L zsh
  if [[ -n "${SORCAR_CLI_BIN_DIR:-}" ]]; then
    case "${PATH:-}" in
      "$SORCAR_CLI_BIN_DIR"|"$SORCAR_CLI_BIN_DIR":*) ;;
      *) builtin export PATH="$SORCAR_CLI_BIN_DIR${PATH:+:$PATH}" ;;
    esac
  fi
}

__sorcar_restore_cli_path

__sorcar_cwd_report() {
  builtin emulate -L zsh
  builtin setopt no_multibyte
  if [[ $PWD != ${__sorcar_cwd_reported-} ]]; then
    builtin typeset -g __sorcar_cwd_reported=$PWD
    local __sorcar_e="" __sorcar_c __sorcar_i
    for (( __sorcar_i = 1; __sorcar_i <= $#PWD; __sorcar_i++ )); do
      __sorcar_c=$PWD[__sorcar_i]
      case $__sorcar_c in
        ([A-Za-z0-9/._~-]) __sorcar_e+=$__sorcar_c ;;
        (*)
          builtin printf -v __sorcar_c '%d' "'$__sorcar_c"
          builtin printf -v __sorcar_c '%%%02X' $(( __sorcar_c & 255 ))
          __sorcar_e+=$__sorcar_c
          ;;
      esac
    done
    builtin typeset -g __sorcar_cwd_encoded=$__sorcar_e
  fi
  builtin printf '\033]7;file://localhost%s\007' "${__sorcar_cwd_encoded-}"
}

__sorcar_precmd() {
  local __sorcar_exit=$?
  builtin emulate -L zsh
  if [[ -n "${SORCAR_ZSH_WRAPPER_DIR:-}" && "${ZDOTDIR:-}" == "$SORCAR_ZSH_WRAPPER_DIR" ]]; then
    if [[ -n "${SORCAR_USER_ZDOTDIR:-}" ]]; then
      builtin export ZDOTDIR="$SORCAR_USER_ZDOTDIR"
    else
      builtin unset ZDOTDIR
    fi
    builtin unset SORCAR_ZSH_WRAPPER_DIR
  fi
  if (( ! $+__sorcar_ready_emitted )); then
    builtin typeset -g __sorcar_ready_emitted=1
    __sorcar_restore_cli_path
    __sorcar_cwd_report
    builtin printf '\033]777;sorcar-shell-ready\007'
  else
    __sorcar_cwd_report
  fi
  return "$__sorcar_exit"
}

builtin typeset -ag precmd_functions
(( ${precmd_functions[(Ie)__sorcar_precmd]} )) || precmd_functions+=(__sorcar_precmd)

if [[ -o login && -n "${SORCAR_ZSH_WRAPPER_DIR:-}" ]]; then
  builtin export ZDOTDIR="$SORCAR_ZSH_WRAPPER_DIR"
else
  builtin unset SORCAR_ZSH_WRAPPER_DIR
fi

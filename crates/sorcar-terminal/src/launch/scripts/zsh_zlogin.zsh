# Sorcar zsh startup wrapper (.zlogin).

if [[ -n "${SORCAR_USER_ZDOTDIR:-}" ]]; then
  builtin export ZDOTDIR="$SORCAR_USER_ZDOTDIR"
else
  builtin unset ZDOTDIR
fi
builtin unset SORCAR_ZSH_WRAPPER_DIR

__sorcar_user_file="${ZDOTDIR:-$HOME}/.zlogin"
[[ -r "$__sorcar_user_file" ]] && builtin source -- "$__sorcar_user_file"
builtin unset __sorcar_user_file

if [[ -n "${SORCAR_CLI_BIN_DIR:-}" ]]; then
  case "${PATH:-}" in
    "$SORCAR_CLI_BIN_DIR"|"$SORCAR_CLI_BIN_DIR":*) ;;
    *) builtin export PATH="$SORCAR_CLI_BIN_DIR${PATH:+:$PATH}" ;;
  esac
fi

# Sorcar zsh startup wrapper (.zprofile).

if [[ -n "${SORCAR_USER_ZDOTDIR:-}" ]]; then
  builtin export ZDOTDIR="$SORCAR_USER_ZDOTDIR"
else
  builtin unset ZDOTDIR
fi

__sorcar_user_file="${ZDOTDIR:-$HOME}/.zprofile"
[[ -r "$__sorcar_user_file" ]] && builtin source -- "$__sorcar_user_file"
builtin unset __sorcar_user_file

if [[ -o interactive && -n "${SORCAR_ZSH_WRAPPER_DIR:-}" ]]; then
  builtin export ZDOTDIR="$SORCAR_ZSH_WRAPPER_DIR"
fi

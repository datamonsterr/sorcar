# Sorcar zsh startup wrapper (.zshenv).
# Restores the user's ZDOTDIR while sourcing their .zshenv, then keeps
# ZDOTDIR pointed at this wrapper directory until interactive startup finishes.

if [[ -n "${SORCAR_USER_ZDOTDIR:-}" ]]; then
  builtin export ZDOTDIR="$SORCAR_USER_ZDOTDIR"
else
  builtin unset ZDOTDIR
fi

__sorcar_zdotdir_before="${ZDOTDIR-}"
__sorcar_user_file="${ZDOTDIR:-$HOME}/.zshenv"
[[ -r "$__sorcar_user_file" ]] && builtin source -- "$__sorcar_user_file"
builtin unset __sorcar_user_file

if [[ "${ZDOTDIR-}" != "$__sorcar_zdotdir_before" ]]; then
  if [[ -n "${ZDOTDIR:-}" ]]; then
    builtin export SORCAR_USER_ZDOTDIR="$ZDOTDIR"
  else
    builtin unset SORCAR_USER_ZDOTDIR
  fi
fi
builtin unset __sorcar_zdotdir_before

if [[ -o interactive && -n "${SORCAR_ZSH_WRAPPER_DIR:-}" ]]; then
  builtin export ZDOTDIR="$SORCAR_ZSH_WRAPPER_DIR"
else
  builtin unset SORCAR_ZSH_WRAPPER_DIR
fi

# Sorcar POSIX sh/dash shell integration wrapper (loaded via ENV).

if [ -n "${SORCAR_USER_ENV:-}" ]; then
  ENV="$SORCAR_USER_ENV"
  export ENV
  if [ -r "$SORCAR_USER_ENV" ]; then
    . "$SORCAR_USER_ENV"
  fi
else
  unset ENV
fi

if [ -n "${SORCAR_CLI_BIN_DIR:-}" ]; then
  case "${PATH:-}" in
    "$SORCAR_CLI_BIN_DIR"|"$SORCAR_CLI_BIN_DIR":*) ;;
    *) PATH="$SORCAR_CLI_BIN_DIR${PATH:+:$PATH}"; export PATH ;;
  esac
fi

__sorcar_osc7() {
  case "$PWD" in
    *[!A-Za-z0-9/._~-]*)
      __sorcar_rest="$PWD"
      __sorcar_enc=""
      while [ -n "$__sorcar_rest" ]; do
        __sorcar_tail="${__sorcar_rest#?}"
        __sorcar_ch="${__sorcar_rest%"$__sorcar_tail"}"
        case "$__sorcar_ch" in
          [A-Za-z0-9/._~-]) __sorcar_enc="${__sorcar_enc}${__sorcar_ch}" ;;
          *) __sorcar_enc="${__sorcar_enc}$(LC_ALL=C printf '%%%02X' "'$__sorcar_ch")" ;;
        esac
        __sorcar_rest="$__sorcar_tail"
      done
      printf '\033]7;file://localhost%s\007' "$__sorcar_enc"
      ;;
    *)
      printf '\033]7;file://localhost%s\007' "$PWD"
      ;;
  esac
}

__sorcar_ready_marker="$(printf '\033]777;sorcar-shell-ready\007')"
unset __sorcar_ready_done
PS1='$(__sorcar_osc7)${__sorcar_ready_done-${__sorcar_ready_marker}}${__sorcar_ready_done=}'"${PS1-\$ }"

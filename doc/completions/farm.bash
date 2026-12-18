# bash completion for farm
# One candidate per line: names with spaces or glob characters stay whole.
_farm_reply() {
    COMPREPLY=()
    local line
    while IFS= read -r line; do
        COMPREPLY+=("$line")
    done
}
_farm() {
    local cur prev
    cur="${COMP_WORDS[COMP_CWORD]}"
    prev="${COMP_WORDS[COMP_CWORD-1]}"
    case "$prev" in
        --theme)
            _farm_reply < <(compgen -W "darcula dark-umber grayscale mac-console dos claude-light claude-dark" -- "$cur")
            return
            ;;
        --cwd-file)
            _farm_reply < <(compgen -f -- "$cur")
            return
            ;;
        --completions)
            _farm_reply < <(compgen -W "bash zsh fish" -- "$cur")
            return
            ;;
    esac
    if [[ "$cur" == -* ]]; then
        _farm_reply < <(compgen -W "--theme --cwd-file --check-config --print-default-config --completions --help -h --version -V" -- "$cur")
    else
        _farm_reply < <(compgen -d -- "$cur")
    fi
}
complete -o filenames -F _farm farm

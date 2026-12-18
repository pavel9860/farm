# fish completion for farm
complete -c farm -f -a '(__fish_complete_directories)'
complete -c farm -l theme -x -a 'darcula dark-umber grayscale mac-console dos claude-light claude-dark' -d 'colour theme'
complete -c farm -l cwd-file -r -F -d 'on exit, write the active panel\'s directory to this file'
complete -c farm -l check-config -d 'validate the config file and exit'
complete -c farm -l print-default-config -d 'print the commented default config file'
complete -c farm -l completions -x -a 'bash zsh fish' -d 'print a shell completion script'
complete -c farm -l help -s h -d 'show help'
complete -c farm -l version -s V -d 'show the version'

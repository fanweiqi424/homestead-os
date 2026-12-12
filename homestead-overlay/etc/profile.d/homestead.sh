# Append verified optional components. System commands retain precedence.
for homestead_directory in /var/lib/homestead/current/tree/bin /var/lib/homestead/current/tree/sdk/bin; do
    if [ -d "$homestead_directory" ]; then
        PATH="$PATH:$homestead_directory"
    fi
done
export PATH
unset homestead_directory

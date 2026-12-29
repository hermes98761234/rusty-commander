#!/bin/sh
# Runs Commander Link over real SSH against a container. Needs docker and a musl target.
set -eu
cd "$(dirname "$0")/.."
target=${TARGET:-$(uname -m)-unknown-linux-musl}
rustup target add "$target" >/dev/null
env "CARGO_TARGET_$(echo "$target" | tr 'a-z-' 'A-Z_')_LINKER=rust-lld" cargo build --release --target "$target"
work=$(mktemp -d)
box=rcmd-link-test-$$
trap 'docker rm -f "$box" >/dev/null 2>&1; rm -rf "$work"' EXIT
docker build -q -t rcmd-link-box tests-ssh >/dev/null
ssh-keygen -q -t ed25519 -N '' -f "$work/key"
docker run -d --name "$box" rcmd-link-box >/dev/null
docker cp "target/$target/release/rcmd" "$box:/usr/local/bin/rcmd"
docker exec "$box" sh -c 'mkdir -p /home/remote/.ssh'
docker cp "$work/key.pub" "$box:/home/remote/.ssh/authorized_keys"
docker exec "$box" sh -c 'chown -R remote:remote /home/remote/.ssh && chmod 600 /home/remote/.ssh/authorized_keys'
address=$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$box")
# A private ssh configuration: nothing in ~/.ssh is read or written.
cat > "$work/ssh" <<SSH
#!/bin/sh
exec ssh -F /dev/null -i "$work/key" -o UserKnownHostsFile="$work/known" -o StrictHostKeyChecking=accept-new "\$@"
SSH
chmod +x "$work/ssh"
for i in 1 2 3 4 5 6 7 8 9 10; do "$work/ssh" "remote@$address" true 2>/dev/null && break; sleep 1; done
RCMD_SSH="$work/ssh" RCMD_TEST_HOST="remote@$address" cargo test -p rc-infrastructure commander_link_over_ssh -- --nocapture

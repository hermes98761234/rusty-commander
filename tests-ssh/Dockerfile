# The "other machine" for the Commander Link test: its own file system, address and SSH server.
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends openssh-server && apt-get clean
RUN useradd -m -s /bin/sh remote && passwd -d remote >/dev/null && ssh-keygen -A && mkdir -p /run/sshd
CMD ["/usr/sbin/sshd", "-D", "-e"]

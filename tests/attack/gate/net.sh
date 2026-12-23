sudo sysctl -qw net.ipv4.ip_unprivileged_port_start=1
sudo ip address replace 44.55.66.77/32 dev lo; sudo ip address replace 169.254.169.254/32 dev lo
sudo iptables -I INPUT 1 -j ACCEPT
sed -i 's|^    image: ${ANALYTICS_IMAGE.*|&\n    dns: [44.55.66.77]|' deploy/compose.yml

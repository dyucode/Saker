#!/usr/bin/env bash
# Enable the Intel AX200/AX210 Bluetooth controller and Bluetooth audio on NVIDIA Jetson (JetPack 6/7).
# JetPack blocks the in-tree btusb driver in favour of btrtlusb and disables the A2DP/AVRCP plugins.
# Run with: sudo bash scripts/fix-jetson-bluetooth.sh
set -e

if [ "$(id -u)" -ne 0 ]; then
  echo "Please run with sudo." >&2
  exit 1
fi

echo "[1/4] Allowing the in-tree btusb driver..."
cat > /etc/modprobe.d/zzz-intel-ax200-btusb.conf <<'EOF'
blacklist btrtlusb
install btusb /sbin/modprobe --ignore-install btusb $CMDLINE_OPTS
EOF
echo "btusb" > /etc/modules-load.d/intel-ax200-btusb.conf

echo "[2/4] Enabling Bluetooth audio (A2DP / AVRCP)..."
mkdir -p /etc/systemd/system/bluetooth.service.d
cat > /etc/systemd/system/bluetooth.service.d/zz-enable-a2dp.conf <<'EOF'
[Service]
ExecStart=
ExecStart=/usr/libexec/bluetooth/bluetoothd --noplugin=sap
EOF

echo "[3/4] Reloading driver and service..."
modprobe -r btrtlusb 2>/dev/null || true
modprobe --ignore-install btusb
systemctl daemon-reload
systemctl restart bluetooth
sleep 2
rfkill unblock bluetooth 2>/dev/null || true
bluetoothctl power on 2>/dev/null || true

echo "[4/4] Controller status:"
bluetoothctl show
echo "Done. Open Settings > Bluetooth to pair devices."

#!/bin/bash
# The core process of decky-reloaded alone: its PSS and threads, 30 s after a restart, three times. Run as root on the
# device: sudo bash measure-core.sh "<label>"
for i in 1 2 3; do
  systemctl restart decky-reloaded
  sleep 30
  pid=$(systemctl show -p MainPID --value decky-reloaded)
  pss=$(awk '/^Pss:/{print $2}' "/proc/$pid/smaps_rollup")
  threads=$(awk '/^Threads:/{print $2}' "/proc/$pid/status")
  echo "{\"label\": \"$1\", \"run\": $i, \"core_pss_kib\": $pss, \"core_threads\": $threads}"
done

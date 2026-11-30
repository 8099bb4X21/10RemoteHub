#!/usr/bin/env bash
# Completely uninstall 10RemoteHub (0.3.x & 1.0) system components on macOS.
# Preserves user config under ~/Library/Application Support/RemoteHub unless --purge-config is passed.

set -euo pipefail

if [[ "${EUID}" -ne 0 ]]; then
  echo "需要管理员权限卸载系统驱动与后台组件，正在请求 sudo..."
  exec sudo "$0" "$@"
fi

echo "==> 停止运行中的 10RemoteHub 进程..."
pkill -f "/Applications/10RemoteHub.app" >/dev/null 2>&1 || true
for plist in /Library/LaunchDaemons/org.remotehub.device-helper.plist /Library/LaunchDaemons/org.remotehub.mac-helper.plist; do
  if [[ -f "$plist" ]]; then
    launchctl bootout system "$plist" >/dev/null 2>&1 || true
    rm -f "$plist"
  fi
done
rm -f /var/run/org.remotehub.mac-helper.sock
pkill -f "/Library/PrivilegedHelperTools/10RemoteHub" >/dev/null 2>&1 || true

echo "==> 删除主程序、旧版采集助手与虚拟麦克风驱动..."
rm -rf "/Applications/10RemoteHub.app"
rm -rf "/Library/PrivilegedHelperTools/10RemoteHub"
rm -rf "/Library/Audio/Plug-Ins/HAL/RemoteHubAudio.driver"

echo "==> 清理用户自启动项、安装记录并刷新 CoreAudio..."
if [[ -n "${SUDO_USER:-}" ]]; then
  USER_HOME="$(dscl . -read "/Users/${SUDO_USER}" NFSHomeDirectory | awk '{print $2}')"
  rm -f "${USER_HOME}/Library/LaunchAgents/org.remotehub.desktop.plist"
fi
for pkg in org.remotehub.desktop org.remotehub.desktop.setup org.remotehub.device-helper org.remotehub.audio; do
  pkgutil --forget "${pkg}" >/dev/null 2>&1 || true
done
killall coreaudiod >/dev/null 2>&1 || true

if [[ "${1:-}" == "--purge-config" && -n "${SUDO_USER:-}" ]]; then
  USER_HOME="$(dscl . -read "/Users/${SUDO_USER}" NFSHomeDirectory | awk '{print $2}')"
  if [[ -d "${USER_HOME}/Library/Application Support/RemoteHub" ]]; then
    BACKUP="${USER_HOME}/Library/Application Support/RemoteHub-backup-$(date +%Y%m%d-%H%M%S)"
    mv "${USER_HOME}/Library/Application Support/RemoteHub" "${BACKUP}"
    echo "==> 已将旧配置备份至：${BACKUP}"
  fi
fi

echo "==> 10RemoteHub 卸载完成。"

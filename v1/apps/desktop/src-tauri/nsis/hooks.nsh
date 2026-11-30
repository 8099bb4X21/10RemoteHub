; 10RemoteHub Official Windows NSIS Installer Hooks
;
; Executed under the single installer UAC elevation:
; - NSIS_HOOK_POSTINSTALL:
;   1. Runs 10RemoteHubDriverService (--install-takeover --best-effort) for present
;      supported USB receivers (official Microsoft winusb.inf + DeviceInterfaceGUIDs verification).
;   2. Runs 10RemoteHubDriverService (--install-vbcable --best-effort) to install the bundled
;      official standard VB-CABLE virtual microphone (AS IS, Donationware by VB-Audio Software,
;      www.vb-cable.com) while preserving the user's original default speakers and microphone.
;   3. Installs (or, after an upgrade, starts again) the 补键组件 (--install-keytap): idle until
;      a Bluetooth remote whose keys Windows drops is in use, so every install has it. Exit code
;      3 means Windows must restart once first; the finish page then offers a restart.
; - NSIS_HOOK_PREUNINSTALL: restores every USB interface tagged with 10RemoteHubManaged=1
;   back to stock Windows inbox drivers, removes the 补键组件 and cleans up any legacy SCM entry.
;   On an upgrade (a newer installer runs this uninstaller in place) takeovers and the 补键组件
;   are kept; the 补键组件 is only stopped and NSIS_HOOK_POSTINSTALL starts it again.

!macro NSIS_HOOK_POSTINSTALL
  IfFileExists "$INSTDIR\10RemoteHubDriverService.exe" 0 _rh_skip_postinstall_helpers
    DetailPrint "正在检查并准备遥控器专属接收组件..."
    nsExec::ExecToLog '"$INSTDIR\10RemoteHubDriverService.exe" --install-takeover --vid 0416 --pid 0602 --best-effort'
    Pop $0
    IntCmp $0 0 _rh_takeover_ok _rh_takeover_fail _rh_takeover_fail
    _rh_takeover_ok:
      DetailPrint "接收器组件检查已完成。"
      Goto _rh_after_takeover
    _rh_takeover_fail:
      DetailPrint "接收器组件暂未完成（代码 $0），可在应用「通用设置」中重试。"
    _rh_after_takeover:
    DetailPrint "正在准备虚拟麦克风组件 VB-CABLE（来源：www.vb-cable.com）..."
    DetailPrint "VB-CABLE is a donationware, all participations are welcome.（VB-CABLE 是捐赠软件，欢迎到官网捐赠支持作者）"
    nsExec::ExecToLog '"$INSTDIR\10RemoteHubDriverService.exe" --install-vbcable --best-effort'
    Pop $0
    IntCmp $0 0 _rh_vbcable_ok _rh_vbcable_check_warn _rh_vbcable_check_warn
    _rh_vbcable_ok:
      DetailPrint "虚拟麦克风组件检查已完成（已保护系统默认扬声器与麦克风）。"
      Goto _rh_after_vbcable
    _rh_vbcable_check_warn:
      IntCmp $0 3 _rh_vbcable_audio_warn _rh_vbcable_fail _rh_vbcable_fail
    _rh_vbcable_audio_warn:
      DetailPrint "虚拟麦克风驱动已安装，但系统默认扬声器/麦克风自动还原未完全成功，请在 Windows 声音设置中检查默认设备。"
      Goto _rh_after_vbcable
    _rh_vbcable_fail:
      DetailPrint "虚拟麦克风组件暂未完成（代码 $0），可在应用「通用设置」中一键补装。"
    _rh_after_vbcable:
    ; 补键组件: creates the service, or starts the one kept across an upgrade.
    DetailPrint "正在准备补键组件（补回部分蓝牙遥控器被 Windows 丢掉的按键）..."
    nsExec::ExecToLog '"$INSTDIR\10RemoteHubDriverService.exe" --install-keytap'
    Pop $0
    IntCmp $0 0 _rh_keytap_ok _rh_keytap_check_restart _rh_keytap_check_restart
    _rh_keytap_ok:
      DetailPrint "补键组件已就绪。"
      Goto _rh_skip_postinstall_helpers
    _rh_keytap_check_restart:
      IntCmp $0 3 0 _rh_keytap_fail _rh_keytap_fail
      ; BthPort reads its logging settings only when it loads: the finish page offers a restart.
      DetailPrint "补键组件已装好，重启电脑一次后生效（请用「重启」，关机再开机不算；其他功能现在就能用）。"
      SetRebootFlag true
      Goto _rh_skip_postinstall_helpers
    _rh_keytap_fail:
      DetailPrint "补键组件暂未完成（代码 $0），可在应用「通用设置」中一键补装。"
  _rh_skip_postinstall_helpers:
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  DetailPrint "正在恢复系统原驱动并清理组件..."
  nsExec::ExecToLog 'sc.exe stop 10RemoteHubDriverService'
  nsExec::ExecToLog 'sc.exe delete 10RemoteHubDriverService'
  IfFileExists "$INSTDIR\10RemoteHubDriverService.exe" 0 _rh_skip_preuninstall_restore
    ; Upgrade: a newer installer runs this uninstaller in place ("uninstall.exe _?=<install dir>")
    ; and the updater passes /UPDATE. Keep taken-over receivers, Bluetooth dongles and the
    ; 补键组件 then — the new version keeps using them (reinstalling the 补键组件 would need
    ; another reboot). A normal uninstall runs from a temp copy and removes everything.
    StrCmp $EXEDIR $INSTDIR _rh_upgrade_keep_devices
    IntCmp $UpdateMode 1 _rh_upgrade_keep_devices
    ; 补键组件: stop and remove the key-recovery service and its BthPort settings.
    nsExec::ExecToLog '"$INSTDIR\10RemoteHubDriverService.exe" --uninstall-keytap --best-effort'
    Pop $0
    nsExec::ExecToLog '"$INSTDIR\10RemoteHubDriverService.exe" --uninstall-restore --all-managed --best-effort'
    Pop $0
    IntCmp $0 0 _rh_uninstall_restore_ok _rh_uninstall_restore_fail _rh_uninstall_restore_fail
    _rh_uninstall_restore_ok:
      DetailPrint "受管 USB 接收器驱动已全部恢复为系统默认驱动。"
      Goto _rh_skip_preuninstall_restore
    _rh_uninstall_restore_fail:
      DetailPrint "部分受管 USB 接收器未能自动恢复系统原驱动（代码 $0），请重新插拔接收器后在设备管理器中卸载该设备以自动恢复，或重新运行卸载恢复助手。"
      IfSilent _rh_skip_preuninstall_restore
      MessageBox MB_OK|MB_ICONEXCLAMATION "部分受管 USB 接收器驱动未能自动恢复（代码 $0）。$\r$\n请插上接收器，在 Windows 设备管理器中卸载对应 USB 设备后重新插拔；或重新安装 10RemoteHub，在「通用设置」里把接收器切到「不接管」后再卸载。"
      Goto _rh_skip_preuninstall_restore
    _rh_upgrade_keep_devices:
      ; Only stop the 补键组件 so the new files can replace the helper it runs from;
      ; NSIS_HOOK_POSTINSTALL starts it again.
      nsExec::ExecToLog 'sc.exe stop 10RemoteHubKeyTap'
      Pop $0
      Sleep 1500
      DetailPrint "升级安装：保留接收器、蓝牙棒的接管状态和补键组件。"
  _rh_skip_preuninstall_restore:
!macroend

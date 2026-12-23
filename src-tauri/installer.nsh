; Tauri NSIS 安装钩子：安装/卸载前结束运行中的 AgkeHub，避免 exe 被占用无法写入

!macro NSIS_HOOK_PREINSTALL
  ; 温和 → 强制：先发 WM_CLOSE 让应用自行退出，再兜底 taskkill
  nsExec::Exec 'taskkill /IM agkehub.exe'
  Pop $0
  IntCmp $0 0 +1 +2 0
  Sleep 1200
  nsExec::Exec 'taskkill /F /T /IM agkehub.exe'
  Pop $0
  Sleep 500
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  nsExec::Exec 'taskkill /F /T /IM agkehub.exe'
  Pop $0
  Sleep 500
!macroend

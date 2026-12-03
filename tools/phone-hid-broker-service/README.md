# phone-hid-broker-service

M2 服务宿主：真实 SCM 服务（SYSTEM），内部拉起 `PhoneHidBroker.exe --relay <holderPid> --service --log-file <path>`
子进程。broker 本身不做 SCM 握手（普通控制台程序直接注册为服务会被 SCM 终止）。

注册示例（管理员）：

```
New-Service -Name SayAllPhoneVoiceTestSvc -StartupType Manual -BinaryPathName `
  '"<发布目录>\phone-hid-broker-service.exe" --relay <holderPid> --service --log-file "C:\ProgramData\SayAllPhoneVoiceTest\service.log"'
Start-Service SayAllPhoneVoiceTestSvc
```

边界：`--service` 仅豁免 Administrators 组检查（SYSTEM 依赖设备 ACL 放行）；服务模式暂不
订阅会话事件，锁屏/睡眠由 HoldSession 租约兜底；安装器集成见 Issue #479。

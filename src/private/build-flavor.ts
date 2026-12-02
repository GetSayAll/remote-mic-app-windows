/**
 * 构建态能力：当前构建是否会匿名上传用量。
 *
 * 公开构建保持 `false`。私有构建注入 `windows-membership` 时，用同名文件把
 * 本值覆盖为 `true`；个人中心据此隐藏「数据仅存本机」。
 *
 * 契约见 `docs/architecture/private-component-boundary.md`。
 */
export const anonymousUsageUploadEnabled = false;

# Security policy / 安全政策

This policy covers the Android fork at [Leskior/UtaiSynthesizerMobile](https://github.com/Leskior/UtaiSynthesizerMobile).

## Reporting / 报告漏洞

Use [GitHub private vulnerability reporting](https://github.com/Leskior/UtaiSynthesizerMobile/security/advisories/new) if it is enabled for this repository. Include the app version, Android/device version, reproduction steps and impact. If private reporting is unavailable, open an issue requesting a private contact without posting exploit details or private data.

如发现 Android 应用、模型下载或文件访问相关漏洞，请优先使用上面的私密报告入口；如仓库尚未启用该功能，可提交不含漏洞细节的联络请求。请附应用版本、Android/设备信息、复现步骤与影响。

## Android scope / 安卓范围

- Inference and editing run locally. Model/resource downloads and configured mirror checks can access the network. Android does not provide the upstream desktop auto-updater or local Python training.
- User-selected documents use Android's system document picker and URI permissions. Uninstalling the app may remove its private models, cache, logs and autosaves.
- Release APKs use an Android signing certificate; Debug uses a different certificate. Private keys and passwords are excluded from Git. See [release signing](docs/ANDROID_RELEASE.md).
- Log ZIPs can contain local document names, paths and diagnostic details. Review them before attaching them to public issues.

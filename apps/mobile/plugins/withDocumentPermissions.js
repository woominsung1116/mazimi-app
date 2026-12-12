// expo-image-picker 17 still checks WRITE_EXTERNAL_STORAGE for camera capture
// on API 28 and lower. On newer Android versions all files are app-private
// or selected through the system picker. Keep the legacy grant off API 29+.
const { withAndroidManifest } = require("expo/config-plugins");

module.exports = function withDocumentPermissions(config) {
  return withAndroidManifest(config, mod => {
    const manifest = mod.modResults.manifest;
    const permissions = manifest["uses-permission"] ??= [];
    const name = "android.permission.WRITE_EXTERNAL_STORAGE";
    const existing = permissions.find(entry => entry.$["android:name"] === name);
    const attrs = { "android:name": name, "android:maxSdkVersion": "28" };
    if (existing) Object.assign(existing.$, attrs);
    else permissions.push({ $: attrs });
    return mod;
  });
};

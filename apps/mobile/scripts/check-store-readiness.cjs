const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const ts = require('typescript');
const root = path.resolve(__dirname, '..');
const read = p => fs.readFileSync(path.resolve(root, p), 'utf8');
const expo = JSON.parse(read('app.json')).expo;
const plugin = name => expo.plugins.find(p => Array.isArray(p) && p[0] === name)?.[1];

test('only user-selected images, no recording or overlay, legacy camera write is capped', () => {
  const picker = plugin('expo-image-picker');
  assert.match(picker.cameraPermission, /서류/);
  assert.match(picker.photosPermission, /선택/);
  assert.equal(picker.microphonePermission, false);
  assert.equal(plugin('expo-secure-store').faceIDPermission, false);
  assert.equal(expo.ios.privacyManifests.NSPrivacyTracking, false);
  assert.deepEqual(expo.ios.privacyManifests.NSPrivacyAccessedAPITypes.map(v=>v.NSPrivacyAccessedAPITypeReasons), [['CA92.1'],['C617.1']]);
  for (const p of ['SYSTEM_ALERT_WINDOW','READ_EXTERNAL_STORAGE','READ_MEDIA_IMAGES','READ_MEDIA_VIDEO']) {
    assert.ok(expo.android.blockedPermissions.includes('android.permission.' + p));
  }
  assert.ok(expo.plugins.includes('./plugins/withDocumentPermissions'));
  const pluginCode = read('plugins/withDocumentPermissions.js');
  const mod = { exports: {} };
  new Function('module','require',pluginCode)(mod, () => ({ withAndroidManifest: (config, action)=>action(config) }));
  const state={modResults:{manifest:{}}};
  mod.exports(mod.exports(state));
  assert.deepEqual(state.modResults.manifest['uses-permission'].map(p=>p.$),[{'android:name':'android.permission.WRITE_EXTERNAL_STORAGE','android:maxSdkVersion':'28'}]);
  const source=read('app/document-vault.tsx');
  assert.doesNotMatch(source,/requestMediaLibraryPermissionsAsync/);
  assert.match(source,/requestCameraPermissionsAsync/);
  assert.match(source,/launchImageLibraryAsync/);
});

test('login returns keep programme context but never a message, a code or an offsite URL', () => {
  const js=ts.transpileModule(read('lib/navigation.ts'),{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText;
  const api={};
  new Function('exports','require',js)(api,()=>({Platform:{OS:'web'}}));
  const id='aaaaaaaa-1111-4111-8111-111111111111';
  assert.equal(api.safeLoginReturn('/agent?goal=private&programId='+id+'&code=auth#token'), '/agent?programId='+id);
  assert.equal(api.safeLoginReturn('/document-vault?name=private&id=secret'),'/document-vault');
  for (const url of ['//other','/\\host','/%2fhost','/%255chost','/../login','/login?code=x','https://offsite.invalid']) {
    assert.equal(api.safeLoginReturn(url),null,url);
  }
});

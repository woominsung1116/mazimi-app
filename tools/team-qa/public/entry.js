// A fragment never reaches the proxy. Ordinary visits start the admin
// sign-in. An existing team invitation opens the tester-only view.
const invitation = location.hash;
const team = /^#[\w-]{43}$/.test(invitation);
location.replace(team ? "/team" + invitation : "/login?callbackUrl=%2Fadmin%2Ftests");

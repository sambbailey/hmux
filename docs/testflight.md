# The iPhone app on TestFlight

For your own Apple account and your own phone: internal testing, no beta review.
A build works for 90 days.

## Once

1. **App record.** App Store Connect → **Apps → + → New App**: platform iOS,
   bundle ID `com.hmux.phone`, any SKU. The name must be free in the whole App
   Store; it does not change the name under the icon.
2. **Tester.** The app → **TestFlight → + next to Internal Testing**: name a
   group, then **Invite Testers** and pick yourself.
3. **Alerts.** Store your push key on every machine with
   `push-key … --testflight`: see "Alerts on your iPhone" in
   [remote-daemon.md](remote-daemon.md). The key you use for the app installed
   from your Mac may do: store it and try **Send test**. If Apple refuses it, make
   one with environment **Production**.

## Each build

```sh
APPLE_DEVELOPMENT_TEAM=<team id> scripts/build-testflight.sh
```

It builds the UI and the app, signs it for App Store Connect, checks the result
and prints the path of the `.ipa`. Xcode must be signed in to the account
(Settings → Accounts). The build number is the time in UTC, so it always goes up;
the version is `version` in `phone/tauri.conf.json`.

Upload it with Apple's Transporter app, or with an App Store Connect API key in
`~/.appstoreconnect/private_keys`:

```sh
xcrun altool --upload-app --type ios --file phone/gen/apple/build/arm64/hmux.ipa \
  --apiKey <key id> --apiIssuer <issuer id>
```

After processing, the build says **Missing Compliance**: click **Manage** and
answer. The app has its own SSH encryption (russh with ring): standard
algorithms, not the ones in iOS. `ITSAppUsesNonExemptEncryption` is left out of
Info.plist on purpose, as that answer is the account owner's to give.

Then add the build to the group (**Add Builds**) and install it from the
TestFlight app.

## Privacy manifest

`phone/gen/apple/hmux-phone_iOS/PrivacyInfo.xcprivacy` declares no tracking, no
collected data, and file timestamps of the app's own files. Add an entry when the
app starts to use another API on Apple's required-reason list.

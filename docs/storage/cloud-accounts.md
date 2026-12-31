# Cloud accounts

<Status is="planned" in="0.4" />

OneDrive, Google Drive and Dropbox are opened with a login in your browser. Mountli never sees your password, only a permission that you can withdraw in your account at any time.

## What to expect

| | OneDrive | Google Drive | Dropbox |
|---|---|---|---|
| Replace only if unchanged | Yes | Look right before | Yes |
| Changes from elsewhere | List of changes | List of changes | List of changes |
| Shared with you | Later | Later | Yes |
| Documents without a real file | None | Google Docs open in the browser | Paper opens in the browser |

## Google asks for more

Access to a whole Google Drive is a [restricted permission](https://developers.google.com/identity/protocols/oauth2/production-readiness/restricted-scope-verification). Google checks such apps, and the check can cost money every year. An app that has not been checked is limited to 100 people and shows a warning.

For an open project without income, this is a hurdle. The plan is that you can enter a Google key of your own, as many people do with rclone. The page you are reading will explain it step by step.

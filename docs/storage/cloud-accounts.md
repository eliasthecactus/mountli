# Cloud accounts

<Status is="partly">

You can sign in and use the files in the app on a computer. So far, this has only been tested against imitations of the three services, not with real accounts.

</Status>

OneDrive, SharePoint, Google Drive and Dropbox are opened with a login in your browser. Mountli never sees your password, only a permission that you can withdraw in your account at any time.

## Add one

1. In Mountli, choose **Dropbox**, **Google Drive**, **OneDrive** or **SharePoint**.
2. Enter the key of your own app, as described below. Mountli is not registered with the three services yet.
3. Press **Sign in with the browser**, and agree on the page that opens.
4. Go back to Mountli. It continues by itself.

This works in the app on a Mac, on Windows and on Linux, and with [`mountli add --browser`](/guide/command-line#mountli-add). After the login, the browser has to find its way back to Mountli, and it can only do that on the same computer. On a phone and in the web client, Mountli does not offer these three yet.

## An app of your own

You do this once, and it costs nothing. The app is only a name under which Mountli knocks at the service. Nobody else has to see it.

Mountli asks for the permission to read and write files, and for nothing else.

### Dropbox

1. Open the [App Console](https://www.dropbox.com/developers/apps/create) and sign in.
2. Under **Choose an API**, take **Scoped access**. Under **Choose the type of access**, take **Full Dropbox**. Give the app any name, such as “Mountli of Anna”, and press **Create app**.
3. On the tab **Permissions**, tick `files.metadata.read`, `files.content.read` and `files.content.write`. Press **Submit**.
4. On the tab **Settings**, find **Redirect URIs**, enter this address and press **Add**. Dropbox compares every letter, also the last `/`.

   ```
   http://localhost:28717/
   ```

5. Leave **Allow public clients (Implicit Grant & PKCE)** on **Allow**.
6. Copy the **App key** into Mountli. Mountli does not need the app secret.

If you change the permissions later, sign in again. An old login keeps the old ones.

### Google Drive {#googledrive}

1. Open the [Google Cloud console](https://console.cloud.google.com) and create a project with any name.
2. Under **APIs & Services**, choose **Enable APIs and services**, search for **Google Drive API** and press **Enable**.
3. Open **Google Auth Platform** and press **Get started**. Enter a name and your e-mail address. Under **Audience**, take **External**.
4. Under **Data Access**, press **Add or remove scopes**, and add this one:

   ```
   https://www.googleapis.com/auth/drive
   ```

5. Under **Audience**, press **Publish app**. This matters: as long as the status is **Testing**, Google ends every login after 7 days.
6. Under **Clients**, press **Create client** and take **Desktop app**. There is no address to enter, because Google allows every way back to the same computer for this type.
7. Copy the **Client ID** and the **Client secret** into Mountli. Copy the secret at once, Google may not show it a second time.

At the login, Google warns that it has not checked this app. It is your own app, so press **Advanced** and continue.

### OneDrive

Microsoft wants a directory for this, which comes with every Azure account. A free one is enough.

1. Open the [Microsoft Entra admin center](https://entra.microsoft.com), then **App registrations**, and press **New registration**.
2. Enter any name. Under **Supported account types**, take **Any Entra ID Tenant + Personal Microsoft accounts**. Press **Register**.
3. Open **Authentication** and press **Add Redirect URI**. Take **Mobile and desktop applications**, and enter this under **Custom redirect URIs**, without a port and without a `/` at the end:

   ```
   http://localhost
   ```

4. Open **API permissions**, press **Add a permission**, then **Microsoft Graph** and **Delegated permissions**. Add `Files.ReadWrite` and `offline_access`.
5. Copy the **Application (client) ID** from the page **Overview** into Mountli. Do not create a secret. Microsoft refuses programs on a computer that send one.

With an account from work or school, somebody there may have to allow the app first.

### SharePoint {#sharepoint}

A library of SharePoint is a location of its own, and so is the OneDrive of somebody at work that you can open.

1. Register an app as described for [OneDrive](#onedrive), or take the one that you have already. Add two more permissions in step 4: `Files.ReadWrite.All` and `Sites.Read.All`. They are needed because a library does not belong to you alone. You still see only what you could open in the browser as well.
2. Open the library in your browser and copy the address from there into Mountli. All of these work:

   ```
   https://contoso.sharepoint.com/sites/Team/Shared Documents/Forms/AllItems.aspx
   https://contoso.sharepoint.com/sites/Team/Shared Documents
   https://contoso.sharepoint.com/sites/Team
   ```

   With the last one, Mountli takes the library that the site calls its own, usually **Documents**. A link that somebody made for sharing does not work.
3. To see only one folder of the library, enter it under **Only this folder**.

::: info Documents that change while they arrive
SharePoint and OneDrive at work write something into every document of Office while they store it, for example to which library it belongs. So the document has another size afterwards. Mountli knows that, and loads the new one the next time somebody opens it.
:::

## What to expect

| | OneDrive, SharePoint | Google Drive | Dropbox |
|---|---|---|---|
| Replace only if unchanged | Yes | Look right before | Yes |
| [Earlier versions](/guide/versions) | Yes | Yes | Yes |
| [Trash](/guide/trash) | Only on the website | Yes | Yes, files only |
| Changes from elsewhere | Every open folder is listed | Every open folder is listed | Every open folder is listed |
| Shared with you | Later | Later | What is in your Dropbox |
| Documents without a real file | OneNote notebooks and shortcuts to shared folders are not shown yet | [Google Docs, Sheets, Slides, drawings and forms](#google-docs) open in the browser. Shortcuts are not shown yet | Paper is not shown yet |

**Deleting a folder** also deletes the documents in it that Mountli does not show. All three services keep them in their own trash for a while. For Google Drive and Dropbox, [Mountli shows it](/guide/trash), and for OneDrive the website does.

## Google Docs, Sheets and Slides {#google-docs}

These documents only exist on the website of Google, and there is no file that Mountli could load. So each one is shown as a small page that leads there. Open it, and your browser goes to the document.

| On the website | In Mountli |
|---|---|
| A document called `Plan` | `Plan.gdoc.html` |
| A table | `Plan.gsheet.html` |
| A presentation | `Plan.gslides.html` |
| A drawing, a form | `Plan.gdraw.html`, `Plan.gform.html` |

- **Rename, move and delete** do the same with the real document. Its name has to keep the end, for example `.gdoc.html`.
- **Changes in the page itself are refused**, because Google would put them in the place of your document. Write in the browser.
- **Without a network**, there is only the page, and not what is written in the document. Google has [a setting of its own](https://support.google.com/docs/answer/6388102) for that.
- **A copy of the page is a page**, and not a second document.

## How long a login lasts

| | |
|---|---|
| Dropbox | Until you withdraw it |
| Google Drive | Until you withdraw it, or until Mountli has not used it for 6 months |
| OneDrive, SharePoint | 90 days without use. Each use starts the time again, because Mountli gets a new key and stores it. |

When a login is over, Mountli says so and keeps your changes. Open the location and press **Sign in again**.

## Google asks for more

Access to a whole Google Drive is a [restricted permission](https://developers.google.com/identity/protocols/oauth2/production-readiness/restricted-scope-verification). Google checks such apps, and the check can cost money every year. An app that has not been checked is limited to 100 people and shows a warning.

For an open project without income, this is a hurdle. That is why you can always use a key of your own here, as many people do with rclone. There is a smaller permission without this check, but with it, Mountli would only see files that it has created itself.

## For those who build Mountli

With these variables, a build brings its own registration, and nobody has to enter a key. They are read while the program is compiled.

| Variable | Content |
|---|---|
| `MOUNTLI_DROPBOX_CLIENT` | App key |
| `MOUNTLI_GOOGLE_CLIENT` | Client ID |
| `MOUNTLI_GOOGLE_SECRET` | Client secret. Google wants it, and says that it [is not a secret](https://developers.google.com/identity/protocols/oauth2#installed) in a program that people install. |
| `MOUNTLI_MICROSOFT_CLIENT` | Application (client) ID |

The registration is the same as above.

# Changed in two places

<Status is="works" />

You edited a file on the train, and somebody else changed the same file on the server. Many programs let the last one win, and the other change is gone. Mountli keeps both.

## What happens

1. Mountli is about to send your version and asks the server: is this still the version that was opened here?
2. It is not. So Mountli does not replace anything.
3. The version from the server keeps the name. Yours is put next to it, as `Floor plan (from this device, 31 Dec).dwg`, and is sent to the server too.
4. The location shows <TwoDots place="conflict" />.

**From that moment, both versions are safe in both places.** The sign only waits for your decision, and there is no hurry.

If both sides contain exactly the same, there is nothing to decide, and Mountli says nothing.

## Your three choices

| | Result |
|---|---|
| **Keep both** | Both files stay, the sign disappears |
| **Use mine** | Yours gets the original name and replaces the other version |
| **Use the server’s** | Yours is deleted, here and on the server |

The last two cannot be undone, except with the [trash](./trash) or the [earlier versions](./versions) of your server. If you are not sure, choose **Keep both** and look at the two files first.

## Other meetings of two changes

| Here | On the server | Result |
|---|---|---|
| Changed | Deleted | Your version is created again. A change counts more than a deletion. |
| Deleted | Changed | The changed version comes back |
| Renamed | Changed | The new name with the new content |
| A new file | Another new file with the same name | Both, as above |
| A folder deleted | Something new in this folder | The folder stays, with what is new |

## When it cannot be noticed in time

Some servers have no way to say “replace this only if nobody changed it”. There, Mountli looks right before it replaces the file, and a tiny gap remains. [Which storage closes the gap](/storage/#what-protects-a-newer-file)

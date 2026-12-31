# Changed in two places

<Status is="planned" in="0.1" />

You edited a file on the train, and somebody else changed the same file on the server. Many programs let the last one win, and the other change is gone. Mountli keeps both.

## What happens

1. Mountli is about to send your version and asks the server: is this still the version that was opened here?
2. It is not. So Mountli does not replace anything.
3. The version from the server keeps the name. Yours is put next to it, as `Floor plan (from this device, 31 Dec).dwg`, and is sent to the server too.
4. The location shows <TwoDots place="conflict" />.

**From that moment, both versions are safe in both places.** The sign only waits for your decision, and there is no hurry.

## Your three choices

| | Result |
|---|---|
| **Keep both** | Both files stay, the sign disappears |
| **Use mine** | Yours gets the original name. The other version goes to the trash of your device. |
| **Use the server’s** | Yours goes to the trash of your device |

## When it cannot be noticed in time

Some servers have no way to say “replace this only if nobody changed it”. There, Mountli looks right before it replaces the file, and a tiny gap remains. [Which storage closes the gap](/storage/#what-protects-a-newer-file)

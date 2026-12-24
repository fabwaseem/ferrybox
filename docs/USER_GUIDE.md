# User guide

**Search commands** (Ctrl+K) finds every command by name, and F1 lists
all shortcuts.

## The window

Two panes, each with tabs. Either side can show this computer or a server. Below them is the strip, where every running
transfer travels from one side to the other. Ctrl+J opens the full list of transfers.

## Add a server

Choose **New site** (Ctrl+N) and pick the kind of server.

| Kind | You need |
|---|---|
| SFTP | Server, user name, and a password, a key file or a running SSH agent |
| FTP | Server and user name. Encryption is on unless you turn it off |
| S3 storage | Service or endpoint, bucket, access key and secret key |
| WebDAV | Web address, user name and password |

Leave the password empty if you would rather type it each time.

**First visit.** Ferrybox shows the server's fingerprint. Compare it with the one from your host or administrator; you can
paste theirs in and Ferrybox compares it for you. If a known server later shows another fingerprint, everything stops. That
happens when a server is set up again, and also when somebody poses as it, so ask before you accept.

**Bring sites over.** Menu > Import sites reads FileZilla, WinSCP or your SSH config, and only the one you choose. Saved
passwords come along only if you tick the box.

## Copy files

Select files and press F5, use the arrow between the panes, or drag them across. Files can be dropped in from other
programs. On Windows they can also be dragged out.

If a file is already there, Ferrybox asks. Settings > Transfers has a fixed rule instead, the number of transfers at once and
a speed limit.

A lost connection is tried again by itself. After a restart, unfinished transfers wait until you choose **Resume**.

## Compare and deliver

1. Open the two folders and choose **Compare** (Ctrl+D).
2. Choose the direction, what counts as different, and whether files missing on one side are deleted on the other.
3. Read the warnings, then the list. Each row can be changed. The small page icon shows which lines differ.
4. Optional: write down what changed, and give the address of a page to check.
5. Choose **Deliver**. Deleting needs one more tick.

Files go up under hidden names, are read back and compared, and then go live together. If a file on the server changed while
they were loading, nothing goes live. If the page answered before and fails afterwards, the strip says so and offers the way
back.

S3 cannot switch several files at once. There they go live one after the other, pages last.

## Routes

**Save as route** in the Compare window keeps both folders and the rules. **Routes** (Ctrl+Shift+D) opens it again. A route
remembers what the server looked like after the last delivery, so it can tell you what somebody else changed since.

## Logbook and undo

**Logbook** (Ctrl+Shift+Z) lists what Ferrybox changed. For each entry you can:

- **Undo** all of it or single files. Ferrybox first checks whether somebody changed them again.
- Ask **Is it still as delivered?** to compare the server with what you sent.
- **Save receipt**, an HTML page with every file and its checksum for your client. It is your own statement, not an
  independent proof.

Old versions are kept for 30 days unless you choose otherwise under Settings > Deliveries, and take 5 GB at most. Files over
50 MB, a setting too, are changed without an old version. On S3, undo brings back content but not metadata.

## Edit on the server

Select a file and press F4. It opens in your editor, and each save is uploaded. If the server copy changed meanwhile,
Ferrybox asks what to do instead of overwriting it. Choose the editor under Settings > General.

## Files in detail

- **Space** shows images, video, text and code.
- **Alt+Enter** shows details. For S3 that includes the content type, metadata and storage class.
- The context menu has permissions (SFTP, and FTP where the server allows it) and share links (S3).
- **F2** renames, **F7** makes a folder, **Delete** deletes. On this computer files go to the Recycle Bin or trash. On a
  server Ferrybox can keep a copy first, so the Logbook can bring them back.

## Without a mouse

Tab changes to the other pane. F6 and Shift+F6 move between title bar, panes and strip. Typing a name jumps to it.

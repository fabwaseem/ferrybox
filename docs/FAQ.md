# Questions and answers

**Is it really free?**
Yes, all of it, for private and business use. There is no paid version. It is free software under the AGPL-3.0.

**May I use it for client work?**
Yes. The licence matters when you pass Ferrybox itself on or change it and let others use it over a network: then you must
offer them the source under the same licence. The files you transfer are yours.

**Why does Windows warn me?**
The app is not signed, because certificates cost money every year. [INSTALL.md](INSTALL.md) explains how to check your
download.

**Is it safe to use on an important website?**
It is a first release that nobody outside the project has tried. It is tested a lot, but keep your own backup.

**What happens if my connection drops in the middle of a delivery?**
While files are loading, visitors still see the old site, and loading continues later. If it drops while files go live,
Ferrybox finishes the switch or puts the old site back once it can reach the server.

**Why does a delivery take twice as long as copying?**
Every file is read back from the server and compared before it goes live.

**Can it go through a jump host, or ask for a one-time code?**
Not yet. See the [roadmap](../ROADMAP.md).

**Does it work with AWS S3, R2, B2 or Wasabi?**
It should, and there are presets, but nobody has tried it against the real services. Try it with a test bucket first and
please [report](https://github.com/fabwaseem/ferrybox/issues) how it went.

**Can I drag files from a server into another program?**
On Windows, yes. On Linux, not yet; copy them to the other pane instead.

**Saving a password fails on Linux.**
Ferrybox needs a running keyring with the Secret Service, such as GNOME Keyring or KWallet. Or leave the password empty.

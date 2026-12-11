# Bundled Setup fonts

The Windows Setup executable embeds the following unmodified fonts. It loads
them only for its own window from memory. No download, font installation, or
change to the Windows font settings is required. Packed Setup files carry the
same fonts and license notices as the compiler stub.

| Font file | Pinned source | SHA-256 |
| --- | --- | --- |
| BarlowSemiCondensed-SemiBold.ttf | [Google Fonts, 89f5431](https://github.com/google/fonts/tree/89f5431ff0db41bd2fe3f7ba21a723a01622428b/ofl/barlowsemicondensed) | bd299f4bc5b44d30be8d42e9bad3a5df7d66af1cd55d0ed72a8b8916360a1424 |
| SourceSans3-Regular.otf | [Adobe Source Sans, 87b37a2](https://github.com/adobe-fonts/source-sans/tree/87b37a2daaed80fcb8e8ccb0085c4d72ddade12e/OTF) | 08df266400933d3178d081a45f94a08814c3e55b4b7dd2e0ff69cb1329f13ab6 |
| SourceSans3-Semibold.otf | [Adobe Source Sans, 87b37a2](https://github.com/adobe-fonts/source-sans/tree/87b37a2daaed80fcb8e8ccb0085c4d72ddade12e/OTF) | 36f1cd2c344aa3109e64429bce41a41e4b2b923beb2db19b8dbf9bb56f05a4f9 |

Use `Setup.exe --third-party-notices` to read the embedded
[Barlow](Barlow-OFL.txt) and [Source Sans 3](SourceSans3-OFL.md) notices.

## Developer notes

Win32 GDI uses the legacy names from these static files, including the
`SemiBold` and `Semibold` suffixes. A misspelled name can silently select a
different font. The Windows tests resolve the requested names in a real
device context, and verify that the font changes when the user switches
between Latin and non-Latin languages or turns on high contrast. Paths,
license text, and logs retain Windows fonts because their text may contain
any script.
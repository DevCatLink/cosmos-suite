Cosmos Write uses the work of others. These parts are separate files or libraries with their own licences.

Files in the folder "german" (Cosmos Write reads them when it runs, and works without them, then without German):
- de.dic, de.aff: German dictionary igerman98 (npm package dictionary-de 3.0.0), Copyright (C) Bjoern Jacke.
  GPL version 2 or 3: LICENSE-german-dictionary.txt, GPL-2.0.txt, GPL-3.0.txt. The files are unchanged and are their own source.
  Origin: https://www.j3e.de/ispell/igerman98/ and https://github.com/wooorm/dictionaries
- de_rules.bin, de_tokenizer.bin: German rules and word data of LanguageTool 5.2, converted by nlprule 0.6.4, only unpacked by us.
  LGPL 2.1: LGPL-2.1.txt. You may replace them with your own version of these files.
  Origin and source: https://github.com/bminixhofer/nlprule (release 0.6.4) and https://github.com/languagetool-org/languagetool (v5.2)

Libraries inside GalaxyWrite.exe:
- harper-core 3.2.0 and its parts (English grammar and dictionary), Apache 2.0: harper-Apache-2.0.txt, https://github.com/Automattic/harper
- nlprule 0.6.4 (runs the German rules), MIT or Apache 2.0: nlprule-MIT.txt, https://github.com/bminixhofer/nlprule
- spellbook 0.4.2 (reads the German dictionary), MPL 2.0, unchanged: spellbook-MPL-2.0.txt, source: https://crates.io/crates/spellbook/0.4.2

/// A strip key as a person reads it, such as CH02. Only for a strip that has
/// neither a name nor a label.
String plainKey(String key) => key.replaceAll('/', '').toUpperCase();

/// [text] with the keys inside it, such as ch/02, as a person reads them.
String plainKeys(String text) => text.replaceAllMapped(
  RegExp(r'(?<![\w/.:-])[a-z]{2,8}/\d{1,3}(?![\w/])'),
  (key) => plainKey(key[0]!),
);

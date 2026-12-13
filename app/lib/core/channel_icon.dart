/// Stable OpenFader IDs and artwork. Provider wire values never enter this catalog.
class OpenFaderIcon {
  final String id, label, category;
  final bool common;
  const OpenFaderIcon(this.id, this.label, this.category, {this.common = false});
  String? get svgPaths => _paths[id];

  bool matches(String query) {
    final terms = '$label $category $id ${_aliases[id] ?? ''}'.toLowerCase();
    return query.split(RegExp(r'[\s-]+')).every(terms.contains);
  }

  static const _aliases = {
    'kick': 'bass drum',
    'hihat': 'hi hat',
    'guitar1': 'gtr eg',
    'acoustic1': 'gtr ag',
    'vocal1': 'vox lead microphone',
    'wireless': 'vox microphone handheld',
    'backing-vocals': 'bv bgv vox',
    'group': 'choir vox',
    'headset': 'microphone',
    'talkback': 'microphone tb',
    'iem': 'in ear iems',
    'wedge': 'foldback',
    'click': 'metronome',
    'tracks': 'multitrack',
    'reverb': 'fx verb',
    'delay': 'fx echo',
  };
}

const openFaderIcons = <OpenFaderIcon>[
  OpenFaderIcon("kick", "Kick drum", "Drums", common: true),
  OpenFaderIcon("snare", "Snare drum", "Drums", common: true),
  OpenFaderIcon("hihat", "Hi-hat", "Drums", common: true),
  OpenFaderIcon("tom", "Tom", "Drums", common: true),
  OpenFaderIcon("floor-tom", "Floor tom", "Drums", common: true),
  OpenFaderIcon("cymbals", "Cymbals", "Drums", common: true),
  OpenFaderIcon("ride", "Ride", "Drums"),
  OpenFaderIcon("crash", "Crash", "Drums"),
  OpenFaderIcon("percussion", "Percussion", "Drums"),
  OpenFaderIcon("bass1", "Bass guitar", "Strings", common: true),
  OpenFaderIcon("guitar1", "Electric guitar", "Strings", common: true),
  OpenFaderIcon("acoustic1", "Acoustic guitar", "Strings", common: true),
  OpenFaderIcon("ukulele", "Ukulele", "Strings"),
  OpenFaderIcon("strings1", "Violin", "Strings"),
  OpenFaderIcon("cello", "Cello", "Strings"),
  OpenFaderIcon("piano", "Grand piano", "Keys", common: true),
  OpenFaderIcon("keyboards", "Keys", "Keys", common: true),
  OpenFaderIcon("synth", "Synth", "Keys", common: true),
  OpenFaderIcon("trumpet", "Trumpet", "Wind"),
  OpenFaderIcon("sax", "Saxophone", "Wind"),
  OpenFaderIcon("flute", "Flute", "Wind"),
  OpenFaderIcon("vocal1", "Vocal mic", "Vocals", common: true),
  OpenFaderIcon("wireless", "Wireless mic", "Vocals", common: true),
  OpenFaderIcon("headset", "Headset", "Vocals"),
  OpenFaderIcon("backing-vocals", "Backing vocals", "Vocals"),
  OpenFaderIcon("group", "Choir", "Vocals", common: true),
  OpenFaderIcon("talkback", "Talkback", "Vocals"),
  OpenFaderIcon("playback", "Playback", "Playback"),
  OpenFaderIcon("tracks", "Backing tracks", "Playback", common: true),
  OpenFaderIcon("click", "Click track", "Playback"),
  OpenFaderIcon("laptop", "Laptop", "Playback"),
  OpenFaderIcon("phone", "Phone", "Playback"),
  OpenFaderIcon("stream", "Livestream", "Playback"),
  OpenFaderIcon("amp", "Amp", "Stage"),
  OpenFaderIcon("wedge", "Wedge monitor", "Stage", common: true),
  OpenFaderIcon("iem", "In-ear monitors", "Stage", common: true),
  OpenFaderIcon("phones", "Headphones", "Stage"),
  OpenFaderIcon("pa", "PA speaker", "Stage"),
  OpenFaderIcon("sub", "Subwoofer", "Stage"),
  OpenFaderIcon("mixer", "Mixer", "Mix & effects"),
  OpenFaderIcon("fx", "FX", "Mix & effects"),
  OpenFaderIcon("reverb", "Reverb", "Mix & effects"),
  OpenFaderIcon("delay", "Delay", "Mix & effects"),
  OpenFaderIcon("mute-group", "Mute group", "Mix & effects"),
  OpenFaderIcon("dca", "DCA group", "Mix & effects"),
  OpenFaderIcon("drumkit", "Drum kit", "Drums"),
  OpenFaderIcon("cowbell", "Cowbell", "Drums"),
  OpenFaderIcon("bass2", "Bass guitar 2", "Strings"),
  OpenFaderIcon("guitar2", "Guitar 2", "Strings"),
  OpenFaderIcon("guitar3", "Guitar 3", "Strings"),
  OpenFaderIcon("acoustic2", "Acoustic guitar 2", "Strings"),
  OpenFaderIcon("strings2", "Bowed strings 2", "Strings"),
  OpenFaderIcon("vocal2", "Vocalist 2", "Vocals"),
  OpenFaderIcon("wedges", "Wedge monitor 2", "Stage"),
  OpenFaderIcon("arches", "Arches", "Other"),
  OpenFaderIcon("clock", "Clock", "Other"),
  OpenFaderIcon("speaker", "Speaker", "Stage"),
  OpenFaderIcon("prohibited", "Crossed circle", "Other"),
];
OpenFaderIcon? openFaderIcon(String? id) {
  for (final icon in openFaderIcons) {
    if (icon.id == id) return icon;
  }
  return null;
}

enum ChannelIconKind { followProvider, none, catalog, imported }

/// Explicit None differs from absence of an OpenFader override.
class ChannelIconSelection {
  final ChannelIconKind kind;
  final String? id;
  const ChannelIconSelection.followProvider()
      : kind = ChannelIconKind.followProvider,
        id = null;
  const ChannelIconSelection.none()
      : kind = ChannelIconKind.none,
        id = null;
  const ChannelIconSelection.catalog(String this.id)
      : kind = ChannelIconKind.catalog;
  const ChannelIconSelection.imported(String this.id)
      : kind = ChannelIconKind.imported;
  Map<String, Object> toJson() =>
      {'kind': kind.name, 'id': ?id};
  static ChannelIconSelection fromJson(Object? raw) {
    if (raw is! Map) throw const FormatException('Invalid icon selection');
    final id = raw['id'];
    return switch (raw['kind']) {
      'followProvider' => const ChannelIconSelection.followProvider(),
      'none' => const ChannelIconSelection.none(),
      'catalog' when id is String && id.isNotEmpty =>
        ChannelIconSelection.catalog(id),
      'imported' when id is String && RegExp(r'^[a-f0-9]{64}$').hasMatch(id) =>
        ChannelIconSelection.imported(id),
      _ => throw const FormatException('Invalid icon selection'),
    };
  }

  @override
  bool operator ==(Object other) =>
      other is ChannelIconSelection && kind == other.kind && id == other.id;
  @override
  int get hashCode => Object.hash(kind, id);
}

class ResolvedChannelIcon {
  final ChannelIconSelection selection;
  final String? imagePath, reason;
  const ResolvedChannelIcon(this.selection, {this.imagePath, this.reason});
}

enum ChannelIconNativeOutcome { notRequested, unavailable, accepted, failed }

class ChannelIconEditResult {
  final bool saved;
  final String message;
  final ChannelIconNativeOutcome native;
  const ChannelIconEditResult(this.saved, this.message,
      {this.native = ChannelIconNativeOutcome.notRequested});
}

const _paths = <String, String>{
  'cymbals':
      '<path d="M21 22v24L10 56m11-10 10 10m13-22v13l-8 9m8-9 10 9"/><g transform="rotate(-18 21 19)"><path fill="currentColor" d="M4 20q4-3 12-4 5-7 10 0 8 1 12 4-17 5-34 0Z" stroke-width="2.5"/><path d="M21 11V8"/></g><g transform="rotate(17 44 31)"><path fill="currentColor" d="M29 31q5-3 11-4 4-6 8 0 6 1 11 4-15 5-30 0Z" stroke-width="2.5"/><path d="M44 24v-3"/></g>',
  'drumkit':
      '<circle cx="32" cy="40" r="15"/><circle cx="32" cy="40" r="8"/><path d="M8 18v32m48-32v32M4 18l14-5m28 0 14 5M5 54l3-5 4 5m40 0 4-5 3 5M21 25V14h22v11M32 14v10M10 33h5m34 0h5"/>',
  'cowbell':
      '<g transform="rotate(18 32 32)"><path d="M18 16h28l7 35H11ZM26 15V8h12v7M14 44h36"/><circle cx="32" cy="26" r="3" fill="currentColor"/></g>',
  'bass1':
      '<g transform="translate(34 32) scale(.82) rotate(42) translate(-32 -32)" stroke-width="4"><path fill="currentColor" d="M29 6v38h6V7l2-3V-6h-6l-2 6Z" stroke-width="2"/><path d="M29-4h-3m3 6h-3m3 6h-3" stroke-width="3"/><path d="M29 37c-9 0-5-11-10-12-5 9 2 14-1 21-5 10-6 21 10 22 14 1 21-7 16-16-5-8 4-11 0-20-4 8-6 9-9 9"/><path d="M25 46h10m-8 10h10"/><circle fill="currentColor" stroke="none" cx="40" cy="60" r="2.4"/></g>',
  'bass2':
      '<path d="M29 10h6v29h-6ZM26 6h12v7H26Zm-1 22c-12-3-4 8-9 14-6 8-1 16 12 16h8c13 0 18-8 12-16-5-6 3-17-9-14M25 47h14M23 7h2m14 0h2"/>',
  'guitar1':
      '<g transform="translate(32 30) scale(.85) rotate(32) translate(-32 -32)" stroke-width="4"><path fill="currentColor" d="M29 35V6l-2-3 8-10 3 10-3 3v29Z" stroke-width="2"/><path d="M28 25 10 60l22-10 20 10-16-35M28 36h8m-10 7h12"/></g>',
  'guitar2':
      '<g transform="rotate(35 32 32)"><path d="M29 31V10l-2-4 4-5h6v8l-2 3v19M29 29c-6 1-7-3-8-7-7 4-2 13-5 19-7 11 1 19 10 18 8-2 16 4 21-3s-7-14-3-28l-9 5M26 37h11m-12 7h12m-10 7h8"/></g>',
  'guitar3':
      '<path d="M28 32V11l-2-6h12l-2 6v21m-8-4L13 22l7 17-9 17 21-7 21 7-9-17 7-17-15 6M26 36h12m-12 7h12"/>',
  'acoustic1':
      '<g transform="translate(36 32) scale(.80) rotate(42) translate(-32 -32)" stroke-width="4.5"><path d="M28 23c-8-2-15 4-13 12 2 6 2 7-3 12-8 9-1 21 13 22 14 2 25-10 19-21-3-6-2-8 1-13 4-8-1-14-9-12"/><path fill="currentColor" d="M29 36V6l-2-3V-6h10v9l-2 3v30Z" stroke-width="2"/><circle cx="30" cy="42" r="6.4" stroke-width="4"/><path d="M20 56h16" stroke-width="4"/></g>',
  'acoustic2':
      '<path d="M28 29V13l-2-7h12l-2 7v16M25 23c-7 0-12 5-8 12 2 4-5 7-5 13 0 15 40 15 40 0 0-6-7-9-5-13 4-7-1-12-8-12M24 49h16"/><circle cx="32" cy="36" r="6"/>',
  'strings1':
      '<g transform="translate(30 30) scale(.84) rotate(38) translate(-32 -32)"><path d="M28 19q-15-1-12 12c7 0 7 10 0 12-10 12 0 21 13 21s23-9 13-21c-7-2-7-12 0-12q3-13-12-12M29 19V3m-5 6h10m-5 11v16m-6 6h12"/><path fill="currentColor" d="m29 62-3-12h6Z" stroke-width="2"/><circle fill="currentColor" stroke="none" cx="29" cy="2" r="4"/><path d="M51 11v47m5-47q-4 23 0 47" stroke-width="2.6"/></g>',
  'strings2':
      '<path d="M14 8l34 48M50 8 16 56M16 20l-5 4 9 8-6 5 8 7m26-24 5 4-9 8 6 5-8 7M10 6l8 4m36-4-8 4"/>',
  'trumpet':
      '<g transform="rotate(-12 32 32)"><path d="M5 24v8m1-4h32q12 0 20-12v27q-8-9-17-9H18a6 6 0 0 0 0 12h20a6 6 0 0 0 0-12M19 18v20m9-20v20m9-20v20M16 17h6m3 0h6m3 0h6"/></g>',
  'piano':
      '<path d="M7 35V15q0-7 7-7h13c14 0 9 13 21 14q9 1 9 10v13H7ZM8 34h48M12 46v10m39-10v10M32 46v7m-5 0h10"/><path d="M16 35v5m7-5v5m11-5v5m7-5v5m7-5v5" stroke-width="4"/>',
  'keyboards':
      '<rect x="5" y="13" width="54" height="38" rx="4"/><path d="M6 22h52M14 34v16m9-16v16m9-16v16m9-16v16m9-16v16" stroke-width="2.6"/><path fill="currentColor" stroke="none" d="M11 22h6v15h-6zm9 0h6v15h-6zm18 0h6v15h-6zm9 0h6v15h-6z"/>',
  'synth':
      '<rect x="5" y="10" width="54" height="44" rx="5"/><path d="M6 32h52M12 22h4l4-6 5 11 4-5h3M15 33v19m11-19v19m12-19v19m11-19v19" stroke-width="3"/><path d="M15 34v8m11-8v8m23-8v8" stroke-width="6"/><circle fill="currentColor" stroke="none" cx="41" cy="21" r="3.6"/><circle fill="currentColor" stroke="none" cx="51" cy="21" r="3.6"/>',
  'amp':
      '<rect x="8" y="13" width="48" height="42" rx="4"/><path d="M22 13V8h20v5M9 26h46m-41-6h4M15 55v3m34-3v3"/><path d="M32 20h.1m8 0h.1m8 0h.1" stroke-width="4.5"/><circle cx="32" cy="40" r="9"/><circle fill="currentColor" stroke="none" cx="32" cy="40" r="3.5"/>',
  'vocal1':
      '<g transform="translate(30 30) scale(.84) rotate(38) translate(-32 -32)"><circle cx="32" cy="17" r="14"/><path d="M19 14h26M23 29l4 29h10l4-29M27 51h10m-5 8v4"/><path d="M32 36v5" stroke-width="4"/></g>',
  'vocal2':
      '<rect x="21" y="6" width="22" height="34" rx="11"/><path d="M21 17h7m8 0h7m-22 8h7m8 0h7M14 29c0 26 36 26 36 0M32 49v8M22 57h20"/>',
  'group':
      '<circle cx="32" cy="22" r="9"/><path d="M17 52v-5c0-16 30-16 30 0v5ZM17 15a7.5 7.5 0 1 0 0 13m30-13a7.5 7.5 0 1 1 0 13M15 34Q5 34 5 44v3h5m39-13q10 0 10 10v3h-5"/>',
  'phone':
      '<rect x="15" y="5" width="34" height="54" rx="6"/><path d="M27 11h10m-9 41h8"/><path fill="currentColor" d="M28 23v16l12-8Z" stroke-width="2.5"/>',
  'wedge':
      '<path d="M5 42 20 13l39 9-15 29ZM5 42v7l39 9 15-29v-7M44 51v7"/><ellipse cx="27" cy="32" rx="10" ry="8" transform="rotate(-30 27 32)"/><path d="m42 27 6 1-3 6-6-1Z" fill="currentColor" stroke-width="2"/>',
  'wedges':
      '<path d="M6 43 18 19h28l12 24v8H6ZM6 43h52"/><circle cx="26" cy="31" r="7"/><path d="M38 28h6v6h-6Z"/>',
  'mixer':
      '<path d="M12 8v23m0 12v13M32 8v7m0 12v29M52 8v29m0 12v7"/><rect x="5" y="31" width="14" height="12" rx="3"/><rect x="25" y="15" width="14" height="12" rx="3"/><rect x="45" y="37" width="14" height="12" rx="3"/>',
  'arches':
      '<path d="M7 49V36a25 25 0 0 1 50 0v13M17 49V36a15 15 0 0 1 30 0v13M27 49V36a5 5 0 0 1 10 0v13M5 54h54"/>',
  'clock':
      '<circle cx="32" cy="32" r="24"/><path d="M32 17v15l12 7" stroke-width="4.5"/><circle cx="32" cy="32" r="2" fill="currentColor"/>',
  'pa':
      '<rect x="14" y="5" width="36" height="40" rx="4"/><path d="M22 12h20l-4 6H26ZM32 45v6l-11 8m11-8 11 8m-11-8v8"/><circle cx="32" cy="31" r="8"/><circle fill="currentColor" stroke="none" cx="32" cy="31" r="2.8"/>',
  'speaker':
      '<rect x="14" y="6" width="36" height="52" rx="5"/><circle cx="32" cy="38" r="11"/><circle cx="32" cy="17" r="4"/><circle cx="32" cy="38" r="3" fill="currentColor"/>',
  'prohibited':
      '<circle cx="32" cy="32" r="23" stroke-width="5"/><path d="M16 16l32 32" stroke-width="5"/>',
  'kick':
      '<circle cx="32" cy="29" r="23"/><circle cx="32" cy="29" r="16"/><path d="M15 45 8 57h6m35-12 7 12h-6M10 29h5m34 0h5M32 7v5"/><circle fill="currentColor" stroke="none" cx="38" cy="34" r="4.5"/>',
  'snare':
      '<path d="M11 7 40 23M53 7 24 23" stroke-width="4"/><ellipse cx="32" cy="29" rx="25" ry="6"/><path d="M7 29v18c0 9 50 9 50 0V29M7 41c0 9 50 9 50 0M18 35v14m14-13v16m14-17v14"/>',
  'hihat':
      '<path d="M32 6v9m0 16v26M17 57l15-12 15 12M28 8h8"/><path fill="currentColor" d="M7 22q25-15 50 0ZM8 29q24 10 48 0Z" stroke-width="3"/>',
  'tom':
      '<g transform="rotate(-14 32 32)"><ellipse cx="32" cy="16" rx="21" ry="7"/><path d="M11 16v31c0 10 42 10 42 0V16M11 41c0 10 42 10 42 0M21 23v11m22-11v11"/><path d="M19 32h4m18 0h4" stroke-width="4.5"/></g>',
  'floor-tom':
      '<ellipse cx="32" cy="14" rx="20" ry="6"/><path d="M12 14v28c0 9 40 9 40 0V14M12 36c0 9 40 9 40 0M21 20v11m22-11v11M12 32l-4 4v21m44-25 4 4v21M32 49v7"/>',
  'ride':
      '<path d="M32 8v9m0 10v20L18 57m14-10 14 10M32 47v10"/><g transform="rotate(-12 32 22)"><path d="M5 23q4-4 19-5 8-10 16 0 14 1 19 5c-6 8-48 8-54 0Z"/><path d="M7 23q25 4 50 0" stroke-width="2.5"/></g>',
  'crash':
      '<path d="M33 25v8l-13 8v8L9 57m11-8 12 8M33 33l9 6M30 15l3 10"/><g transform="rotate(23 32 23)"><path fill="currentColor" d="M6 24q6-3 19-4 7-8 14 0 13 1 19 4-26 7-52 0Z" stroke-width="2.5"/></g><path d="m43 13 3-6m4 11 7-4M14 28l-6 4"/>',
  'percussion':
      '<ellipse cx="19" cy="15" rx="13" ry="5"/><path d="M6 15c0 16 4 21 6 39q7 4 14 0c2-18 6-23 6-39M7 24q12 6 24 0M12 48q7 3 14 0"/><ellipse cx="47" cy="23" rx="11" ry="4.5"/><path d="M36 23c0 13 4 19 5 31q6 3 12 0c1-12 5-18 5-31M37 31q10 5 20 0"/>',
  'ukulele':
      '<g transform="translate(32 32) rotate(37)"><path d="M-4-10c-8-3-12 5-9 10 2 4 2 5-1 9-7 11 0 21 14 21S21 20 14 9C11 5 11 4 13 0c3-5-1-13-9-10ZM-3 0v-19l-2-10H5L3-19V0M-8-27h3m10 0h3M-8-20h4m8 0h4M-7 19H7"/><circle cx="0" cy="7" r="5.5"/></g>',
  'cello':
      '<path d="M32 6v28M26 11h12m-12 5h12M32 54v5M25 22c-6 0-10 6-6 10 5 3 5 6 0 9-7 8 1 14 13 14s20-6 13-14c-5-3-5-6 0-9 4-4 0-10-6-10M27 39h10"/><circle fill="currentColor" stroke="none" cx="32" cy="6" r="3.8"/><path fill="currentColor" d="M29 46h6l-3 8Z" stroke-width="2"/><path d="M55 8v44" stroke-width="3"/>',
  'sax':
      '<path d="M14 11h8c8 0 7 8 10 14l9 16c6 11-9 16-13 5l-3-10 5-5-22 7 6 2 3 10c7 20 45 9 31-15L36 17C30 8 29 6 22 6h-5Z"/><path d="M8 38l22-7" stroke-width="4.5"/><path d="m35 22-4 3m9 4-4 3m9 4-4 3" stroke-width="3"/>',
  'flute':
      '<g transform="translate(32 32) rotate(45)"><rect x="-5" y="-34" width="10" height="68" rx="2"/><path d="M-5-28H5M-5-12H5M-5 27H5M6-5h4V21H6" stroke-width="2.6"/><rect fill="currentColor" stroke="none" x="-2.4" y="-24" width="4.8" height="8" rx="2.4"/><path d="M0-5h.1M0 3h.1M0 11h.1M0 19h.1" stroke-width="4.5"/></g>',
  'wireless':
      '<g transform="rotate(34 27 32)"><rect x="17" y="8" width="20" height="23" rx="10"/><path d="M18 18h18M20 29l2 29h10l2-29M22 50h10m-5-14v5"/></g><path d="M47 14q6 4 4 11M50 6q12 6 9 21"/>',
  'headset':
      '<path d="M9 32v-4C9 1 51 1 51 28v6M9 27c-6 1-6 13 0 14h5V27ZM51 27h-5v14h5c10 0 10-14 0-14ZM11 41c1 9 7 12 17 12"/><rect fill="currentColor" x="27" y="49" width="13" height="8" rx="4"/><path d="M17 23c4-11 22-11 26 0" stroke-width="3"/>',
  'backing-vocals':
      '<g transform="rotate(-16 17 28)"><rect x="9" y="10" width="16" height="24" rx="8"/><path d="M9 20h16M13 34l1 21h6l1-21"/></g><g transform="rotate(16 47 28)"><rect x="39" y="10" width="16" height="24" rx="8"/><path d="M39 20h16M43 34l1 21h6l1-21"/></g>',
  'talkback':
      '<path d="M12 49v-8q0-6 6-10l9-7M10 49h36l6 8H5Z"/><g transform="rotate(-36 33 20)"><rect x="21" y="13" width="24" height="14" rx="7"/><path d="M36 14v12"/></g><path d="M48 13q6 4 4 11m-1-19q11 6 8 21"/><circle fill="currentColor" stroke="none" cx="36" cy="43" r="2.5"/>',
  'playback':
      '<rect x="6" y="11" width="52" height="39" rx="6"/><path fill="currentColor" d="M26 21v19l16-9.5Z" stroke-width="3"/><path d="M21 57h22m-11-6v6"/>',
  'tracks':
      '<rect x="6" y="10" width="52" height="44" rx="5"/><path d="M7 25h50M7 39h50M18 11v42" stroke-width="3"/><path fill="currentColor" d="M25 15h22v5H25zm8 14h19v6H33zM24 44h16v5H24z" stroke-width="1.5"/><path d="M12 18h.1m0 14h.1m0 14h.1" stroke-width="4"/>',
  'click':
      '<path d="M10 56 25 8h13l4 13m4 14 8 21ZM15 44h34M32 43l21-30M28 17h4m-6 8h4m-6 8h4"/><rect fill="currentColor" x="38" y="24" width="9" height="7" rx="1" transform="rotate(35 42 27)" stroke-width="2"/>',
  'laptop':
      '<rect x="10" y="11" width="44" height="33" rx="3"/><path d="M10 44 4 51q1 3 5 3h46q4 0 5-3l-6-7M27 45h10M18 28h5l4-8 7 16 4-8h8"/>',
  'stream':
      '<path d="M14 11a29 29 0 0 0 0 42m36-42a29 29 0 0 1 0 42M20 18a19 19 0 0 0 0 28m24-28a19 19 0 0 1 0 28"/><path fill="currentColor" d="M27 22v20l15-10Z" stroke-width="3"/>',
  'iem':
      '<path d="M10 22C0 1 32 3 28 19M54 22C64 1 32 3 36 19M16 42q6 4 6 14m26-14q-6 4-6 14"/><path d="M10 21C2 24 6 42 15 42c6 0 10-6 7-11l-5-8q-3-4-7-2ZM54 21c8 3 4 21-5 21-6 0-10-6-7-11l5-8q3-4 7-2Z"/><path d="M21 30l6-3m10 0 6 3" stroke-width="6"/>',
  'phones':
      '<path d="M8 39v-7a24 24 0 0 1 48 0v7M15 26q3-11 17-12 14 1 17 12"/><path d="M15 33C3 33 3 52 15 52m34-19c12 0 12 19 0 19"/><rect fill="currentColor" x="15" y="31" width="8" height="24" rx="3"/><rect fill="currentColor" x="41" y="31" width="8" height="24" rx="3"/>',
  'sub':
      '<rect x="8" y="7" width="48" height="50" rx="5"/><circle cx="32" cy="28" r="15"/><circle fill="currentColor" cx="32" cy="28" r="5"/><path d="M19 50h26" stroke-width="4"/>',
  'fx':
      '<rect x="6" y="10" width="52" height="44" rx="7"/><path d="M15 43V21h12M15 31h10M34 21l15 22m0-22L34 43" stroke-width="4.5"/>',
  'reverb':
      '<path d="M6 26v12m7-24v36m7-44v52m7-40v28m7-34v40m7-31v22m7-25v28m7-21v14" stroke-width="4.5"/>',
  'delay':
      '<path d="M5 45h6V12h7v33h9V22h7v23h9V32h7v13h9"/><path d="M11 54h42" stroke-dasharray="2 7" stroke-width="3"/>',
  'mute-group':
      '<path d="M7 19V9h10m30 0h10v10M7 45v10h10m30 0h10V45"/><path fill="currentColor" d="M10 26h9l12-10v32L19 38h-9Z" stroke-width="2.5"/><path d="m40 26 12 12m0-12L40 38" stroke-width="4"/>',
  'dca':
      '<path d="M11 8v17m0 14v17M32 8v17m0 14v17M53 8v17m0 14v17"/><rect x="5" y="24" width="54" height="16" rx="4"/><path d="M13 32h38" stroke-width="3"/>',
};

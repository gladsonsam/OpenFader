import 'dart:convert';

import 'package:flutter/foundation.dart' show listEquals, mapEquals, setEquals;

import '../engine.dart' show EngineState, Strip, plainKey;
import '../core/model_names.dart';
import 'custom_buttons.dart';
import 'page_layout.dart';
import 'strip_layout.dart';
import 'surface_layout.dart';

/// [unavailable] says why a saved channel cannot be used on this mixer.
typedef LayerChannelOption = ({
  String key,
  String name,
  String? source,
  String? unavailable,
});

final _wordEdge = RegExp(r'([a-z])([A-Z])');

/// Keys of the empty places on a page, beside those of its channels.
const _spacePrefix = 'space:';
bool isSpace(String key) => key.startsWith(_spacePrefix);
String freeSpace(Iterable<String> keys) {
  var n = 1;
  while (keys.contains('$_spacePrefix$n')) {
    n++;
  }
  return '$_spacePrefix$n';
}

const noInputReason = 'No input on this mixer';

/// Use the mixer's strip families for display only. Saved layouts and
/// gestures always refer to the exact key, including non-numeric keys.
LayerChannelOption layerChannel(EngineState engine, Strip strip) {
  final name = strip.name.trim();
  String? label;
  for (final family in engine.topology) {
    final first = family['first'], count = family['count'];
    if (first is! int || count is! int) continue;
    final offset = strip.ch - first;
    if (offset < 0 || offset >= count) continue;
    final keys = family['strip_keys'];
    if (keys is List && (keys.length <= offset || keys[offset] != strip.key)) {
      continue;
    }
    final prefix = family['name_prefix'], title = family['label'];
    if (count == 1 && title is String && title.trim().isNotEmpty) {
      label = title.trim();
    } else if (prefix is String && prefix.trim().isNotEmpty) {
      final words = prefix.trim().replaceAllMapped(
        _wordEdge,
        (m) => '${m[1]} ${m[2]}',
      );
      label = '${words.toUpperCase()} ${offset + 1}';
    }
    break;
  }
  final source = label ?? plainKey(strip.key);
  final unnamed = name.isEmpty || name == strip.key;
  return (
    key: strip.key,
    name: unnamed ? source : name,
    source: unnamed || name.toLowerCase() == source.toLowerCase()
        ? null
        : source,
    unavailable: engine.hasConnector(strip.ch) ? null : noInputReason,
  );
}

List<LayerChannelOption> layerChannels(EngineState engine) => [
  for (final strip in engine.strips)
    if (strip.key != 'main' &&
        engine.hasConnector(strip.ch) &&
        !engine.topology.any((family) {
          if (family['kind'] != 'main') return false;
          final first = family['first'], count = family['count'];
          return first is int &&
              count is int &&
              strip.ch >= first &&
              strip.ch < first + count;
        }))
      layerChannel(engine, strip),
];

/// One page of the mixer: which channels it shows, in which order, and what
/// is different about its strips. The master is not part of a page.
class MixerLayer {
  static const int version = 1;

  static const int minStripsPerPage = 4;
  static const int maxStripsPerPage = 12;
  static const int defaultStripsPerPage = 8;

  final String id;
  final String name;
  final List<String> channelKeys;

  /// Strips that fit the window when the page has no [width].
  final int stripsPerPage;
  // A note an earlier version could save. Kept, not shown.
  final String? deviceHint;
  // Arranged controls for each mixer. A shared copy is filed under the
  // driver and model only, so it never carries the name of a console.
  final Map<String, PageLayout> arrangements;

  /// The mixer this page belongs to. Null shows it on every mixer.
  final String? scope;

  /// Changes to a page that comes with the mixer. [id] is the bank key.
  final bool builtIn;

  /// A built-in page that still shows the channels of its bank.
  final bool followsBank;

  /// Strip width in points on this page. 0 uses the width of the mixer.
  final int width;

  /// Strip layouts that are different on this page.
  final Map<StripKind, StripLayout> strips;

  /// What single channels show here where that is not as on their page, by the
  /// key of the strip.
  final Map<String, StripLayout> channelStrips;

  final PageButtons buttons;

  /// Left out where pages are chosen, except while it is open.
  final bool hidden;

  /// One of the tape colours. Null is none.
  final int? color;

  const MixerLayer({
    required this.id,
    required this.name,
    required this.channelKeys,
    this.stripsPerPage = defaultStripsPerPage,
    this.deviceHint,
    this.arrangements = const {},
    this.scope,
    this.builtIn = false,
    this.followsBank = false,
    this.width = 0,
    this.strips = const {},
    this.channelStrips = const {},
    this.buttons = const {},
    this.hidden = false,
    this.color,
  });

  /// A page that comes with the mixer, before anyone changes it.
  const MixerLayer.bank(this.id, this.name, this.scope)
      : builtIn = true,
        followsBank = true,
        channelKeys = const [],
        stripsPerPage = defaultStripsPerPage,
        deviceHint = null,
        arrangements = const {},
        width = 0,
        strips = const {},
        channelStrips = const {},
        buttons = const {},
        hidden = false,
        color = null;

  /// Driver and model, without the part that names one mixer.
  static String? _modelOf(String? endpoint) {
    if (endpoint == null) return null;
    List<Object?> parts = endpoint.split(':');
    if (endpoint.startsWith('[')) {
      try {
        parts = jsonDecode(endpoint) as List;
      } catch (_) {
        return null;
      }
    }
    return parts.length < 3 ? null : '${parts[0]}:${parts[1]}';
  }

  /// Controls arranged for this mixer, or shared for its model. Another mixer
  /// starts with those of the one the page was built on, and gets its own with
  /// the first change there.
  PageLayout? arrangementFor(String? endpoint) => endpoint == null
      ? null
      : arrangements[endpoint] ??
            arrangements[_modelOf(endpoint)] ??
            // An earlier version could arrange only some channels of a page.
            arrangements.values
                .where(
                  (layout) =>
                      setEquals(layout.strips.toSet(), channelKeys.toSet()),
                )
                .lastOrNull;

  /// The channels this page shows on a mixer, unless it follows a bank.
  List<String> keysFor(String? endpoint) =>
      arrangementFor(endpoint)?.strips ?? channelKeys;

  MixerLayer withArrangement(String endpoint, PageLayout? layout) {
    final next = {...arrangements};
    if (layout == null) {
      next
        ..remove(endpoint)
        ..remove(_modelOf(endpoint));
    } else {
      next[endpoint] = layout;
    }
    return copyWith(arrangements: next);
  }

  /// How the page looks on other mixers, where that is not as on [endpoint].
  Map<String, PageLayout> otherArrangements(String? endpoint) {
    if (builtIn || scope != null) return const {};
    final here = arrangementFor(endpoint);
    if (here == null) return const {};
    final seen = {jsonEncode(here)};
    return {
      for (final MapEntry(:key, :value) in arrangements.entries)
        if (seen.add(jsonEncode(value))) key: value,
    };
  }

  /// This page with the controls that [from] has on [endpoint] as well. They
  /// are those of [from] again, so its later changes show here, unless the
  /// model of [endpoint] has controls of its own.
  MixerLayer takeArrangement(String endpoint, String from) {
    final layout = arrangements[from]!;
    final shared = copyWith(
      channelKeys: layout.strips,
      // The last one with the channels of the page is the one others get.
      arrangements: {...arrangements}
        ..remove(endpoint)
        ..remove(from)
        ..[from] = layout,
    );
    return identical(shared.arrangementFor(endpoint), layout)
        ? shared
        : shared.withArrangement(endpoint, layout);
  }

  /// The model that the key of an arrangement names.
  static String modelLabel(String key) =>
      ModelNames.of((_modelOf(key) ?? key).split(':').last);

  /// A copy for another device. The controls arranged for [endpoint] win over
  /// those for another mixer of the same model.
  MixerLayer shared(String? endpoint) =>
      copyWith(clearScope: true, arrangements: {
        for (final entry in arrangements.entries)
          _modelOf(entry.key) ?? entry.key: entry.value,
        ?_modelOf(endpoint): ?arrangementFor(endpoint),
      });

  /// Buttons that open a page follow it to its new key.
  MixerLayer withPageKeys(Map<String, String> keys) => copyWith(
        buttons: {
          for (final MapEntry(:key, :value) in buttons.entries)
            key: [for (final button in value) button.withPageKeys(keys)],
        },
        arrangements: {
          for (final MapEntry(:key, :value) in arrangements.entries)
            key: value.withPageKeys(keys),
        },
      );

  static String newId() =>
      'layer_${DateTime.now().microsecondsSinceEpoch}';

  MixerLayer copyWith({
    String? id,
    String? name,
    List<String>? channelKeys,
    Map<String, PageLayout>? arrangements,
    String? scope,
    bool? followsBank,
    int? width,
    Map<StripKind, StripLayout>? strips,
    Map<String, StripLayout>? channelStrips,
    PageButtons? buttons,
    bool? hidden,
    int? color,
    bool clearColor = false,
    bool clearScope = false,
  }) =>
      MixerLayer(
        id: id ?? this.id,
        name: name ?? this.name,
        channelKeys: channelKeys ?? this.channelKeys,
        stripsPerPage: stripsPerPage,
        arrangements: arrangements ?? this.arrangements,
        deviceHint: deviceHint,
        scope: clearScope ? null : scope ?? this.scope,
        builtIn: builtIn,
        followsBank: followsBank ?? this.followsBank,
        width: width ?? this.width,
        strips: strips ?? this.strips,
        channelStrips: channelStrips ?? this.channelStrips,
        buttons: buttons ?? this.buttons,
        hidden: hidden ?? this.hidden,
        color: clearColor ? null : color ?? this.color,
      );

  Map<String, Object?> toJson() => {
        'version': version,
        'id': id,
        'name': name,
        'channelKeys': channelKeys,
        'stripsPerPage': stripsPerPage,
        if (deviceHint != null) 'deviceHint': deviceHint,
        if (arrangements.isNotEmpty) 'arrangements': arrangements,
        if (scope != null) 'scope': scope,
        if (builtIn) 'builtIn': true,
        if (followsBank) 'followsBank': true,
        if (width != 0) 'width': width,
        if (strips.isNotEmpty) 'strips': stripsToJson(strips),
        if (channelStrips.isNotEmpty) 'channelStrips': channelStrips,
        if (buttons.isNotEmpty) 'buttons': buttons,
        if (hidden) 'hidden': true,
        if (color != null) 'color': color,
      };

  factory MixerLayer.fromJson(Map<dynamic, dynamic> json) {
    if ((json['version'] as num?)?.toInt() != version) {
      throw const FormatException('unsupported mixer layer version');
    }
    final id = json['id'];
    if (id is! String || id.isEmpty) {
      throw const FormatException('invalid mixer layer id');
    }
    final rawName = json['name'];
    final name = rawName is String && rawName.trim().isNotEmpty
        ? rawName.trim()
        : 'Page';
    // Unknown channel keys are kept here and ignored at resolve time, so a
    // layer survives desk reconfigurations without losing its order.
    final seen = <String>{};
    final keys = <String>[];
    final rawKeys = json['channelKeys'];
    if (rawKeys is List) {
      for (final entry in rawKeys) {
        if (entry is String && entry.isNotEmpty && seen.add(entry)) {
          keys.add(entry);
        }
      }
    }
    final rawDensity = json['stripsPerPage'];
    final density = rawDensity is num
        ? rawDensity.toInt().clamp(minStripsPerPage, maxStripsPerPage)
        : defaultStripsPerPage;
    final rawHint = json['deviceHint'];
    final arrangements = <String, PageLayout>{};
    final saved = json['arrangements'];
    if (saved is Map) {
      for (final entry in saved.entries) {
        final key = entry.key;
        if (key is! String || key.isEmpty || key.length > 512) continue;
        final layout = PageLayout.decode(entry.value);
        if (layout != null) arrangements[key] = layout;
      }
    }
    final hint = rawHint is String && rawHint.trim().isNotEmpty
        ? rawHint.trim()
        : null;
    return MixerLayer(
      id: id,
      name: name,
      channelKeys: List.unmodifiable(keys),
      stripsPerPage: density,
      deviceHint: hint,
      arrangements: Map.unmodifiable(arrangements),
      scope: json['scope'] is String ? json['scope'] as String : null,
      builtIn: json['builtIn'] == true,
      followsBank: json['followsBank'] == true,
      width: SurfaceLayout.cleanWidth(json['width']),
      strips: stripsFromJson(json['strips']),
      channelStrips: channelStripsFromJson(json['channelStrips']),
      buttons: pageButtonsFromJson(json['buttons']),
      hidden: json['hidden'] == true,
      color: switch (json['color']) {
        final int color when color >= 0 => color,
        _ => null,
      },
    );
  }

  /// [from] is what the mixer has that they were made on.
  static String encodeList(List<MixerLayer> layers, {Object? from}) =>
      jsonEncode([
        ...layers,
        if (from != null) {'from': from},
      ]);

  /// Reads shared text. Null means it is not a list of pages.
  static List<MixerLayer>? tryDecodeList(String raw) {
    try {
      final decoded = jsonDecode(raw);
      return decoded is List ? decodeAll(decoded) : null;
    } catch (_) {
      return null;
    }
  }

  /// Skips single entries that cannot be read, so one never loses the rest.
  static List<MixerLayer> decodeAll(Object? data) {
    final layers = <MixerLayer>[];
    final seen = <Object>{};
    if (data is! List) return layers;
    for (final entry in data.whereType<Map>()) {
      try {
        final layer = MixerLayer.fromJson(entry);
        if (seen.add((layer.id, layer.scope, layer.builtIn))) layers.add(layer);
      } catch (_) {
        continue;
      }
    }
    return List.unmodifiable(layers);
  }

  /// Whether a shared copy would add nothing to this layer.
  bool sameAs(MixerLayer shared) =>
      name == shared.name &&
      listEquals(channelKeys, shared.channelKeys) &&
      stripsPerPage == shared.stripsPerPage &&
      deviceHint == shared.deviceHint &&
      width == shared.width &&
      hidden == shared.hidden &&
      color == shared.color &&
      mapEquals(strips, shared.strips) &&
      mapEquals(channelStrips, shared.channelStrips) &&
      jsonEncode(buttons) == jsonEncode(shared.buttons) &&
      shared.arrangements.entries.every((entry) =>
          arrangements.entries.any((own) =>
              (own.key == entry.key || _modelOf(own.key) == entry.key) &&
              jsonEncode(own.value) == jsonEncode(entry.value)));

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is MixerLayer &&
      id == other.id &&
      name == other.name &&
      scope == other.scope &&
      builtIn == other.builtIn &&
      followsBank == other.followsBank &&
      width == other.width &&
      hidden == other.hidden &&
      color == other.color &&
      mapEquals(strips, other.strips) &&
      mapEquals(channelStrips, other.channelStrips) &&
      jsonEncode(buttons) == jsonEncode(other.buttons) &&
      listEquals(channelKeys, other.channelKeys) &&
      stripsPerPage == other.stripsPerPage &&
      deviceHint == other.deviceHint &&
      jsonEncode(arrangements) == jsonEncode(other.arrangements);

  @override
  int get hashCode => Object.hash(
      id, name, scope, width, stripsPerPage, Object.hashAll(channelKeys));
}

/// Built-in layer preset templates (P4).
///
/// Each template carries a display [name] plus lowercase substring
/// [matchers] run against the live strip names/keys. Resolution is a pure
/// function of the current strip list: unknown keys are never produced
/// (only live keys are picked), an empty topology yields an empty layer
/// instead of crashing, and no match at all falls back to the first
/// [fallbackCount] channels so the new layer is never mysteriously empty.
class MixerLayerTemplate {
  final String key;
  final String name;
  final List<String> matchers;
  final int fallbackCount;

  const MixerLayerTemplate({
    required this.key,
    required this.name,
    required this.matchers,
    required this.fallbackCount,
  });

  /// Resolve this template against live [channels] (master already
  /// excluded by the catalog builders). Never throws.
  MixerLayer resolve(List<LayerChannelOption> channels) {
    final picked = <String>[];
    for (final option in channels) {
      final haystack = '${option.name} ${option.key}'.toLowerCase();
      var hit = false;
      for (final matcher in matchers) {
        if (matcher.isNotEmpty && haystack.contains(matcher)) {
          hit = true;
          break;
        }
      }
      if (hit && !picked.contains(option.key)) picked.add(option.key);
    }
    if (picked.isEmpty && channels.isNotEmpty) {
      for (final option in channels) {
        if (picked.length >= fallbackCount) break;
        if (!picked.contains(option.key)) picked.add(option.key);
      }
    }
    return MixerLayer(
      id: MixerLayer.newId(),
      name: name,
      channelKeys: picked,
    );
  }

  static const vocals = MixerLayerTemplate(
    key: 'vocals',
    name: 'Vocals',
    matchers: [
      'voc',
      'vox',
      'vocal',
      'lead',
      'choir',
      'harm',
      'singer',
      'mic',
    ],
    fallbackCount: 4,
  );

  static const drums = MixerLayerTemplate(
    key: 'drums',
    name: 'Drums',
    matchers: [
      'kick',
      'snare',
      'hat',
      'tom',
      'drum',
      'perc',
      'cymbal',
      'overhead',
      'room',
    ],
    fallbackCount: 8,
  );

  static const band = MixerLayerTemplate(
    key: 'band',
    name: 'Band',
    matchers: [
      'gtr',
      'guitar',
      'bass',
      'key',
      'piano',
      'organ',
      'synth',
      'drum',
      'perc',
      'vox',
      'vocal',
      'sax',
      'trumpet',
      'horn',
      'string',
    ],
    fallbackCount: 8,
  );

  static const stream = MixerLayerTemplate(
    key: 'stream',
    name: 'Stream',
    matchers: [
      'stream',
      'usb',
      'record',
      'main',
      'broadcast',
      'phone',
      'bluetooth',
      'mix',
    ],
    fallbackCount: 2,
  );

  static const List<MixerLayerTemplate> all = [
    vocals,
    drums,
    band,
    stream,
  ];
}

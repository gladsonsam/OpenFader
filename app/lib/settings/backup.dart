import 'dart:convert';
import 'dart:typed_data';

import 'package:file_picker/file_picker.dart';

import '../core/channel_preset.dart';
import '../core/file_dialog.dart';
import '../core/fx_presets.dart';
import '../core/monitor_preset.dart';
import '../core/prepared_show.dart';
import '../core/processor_presets.dart';
import '../mixer/layout_setups.dart';
import 'beside.dart';
import 'channel_presets.dart';
import 'fx_presets.dart';
import 'mixes.dart';
import 'monitor_presets.dart';
import 'processor_presets.dart';

/// What a backup can hold, each on its own to bring back.
enum BackupPart {
  mixes('Mixes'),
  shows('Shows'),
  prepared('Prepared shows'),
  snapshots('Snapshots'),
  layouts('Layouts'),
  presets('Presets');

  const BackupPart(this.label);
  final String label;
}

/// The presets of every library on this device.
class BackupPresets {
  final List<ProcessorPreset> processor;
  final List<SavedChannelPreset> channel;
  final List<FxPreset> effect;
  final List<SavedMonitorPreset> monitor;
  const BackupPresets({
    this.processor = const [],
    this.channel = const [],
    this.effect = const [],
    this.monitor = const [],
  });

  int get count =>
      processor.length + channel.length + effect.length + monitor.length;

  /// Everything that can be read, and in words what cannot.
  static Future<({BackupPresets presets, List<String> damaged})> read(
    ProcessorPresetLibrary processor,
  ) async {
    final damaged = <String>[];
    var unread = 0;
    Future<List<T>> all<T>(
      String name,
      Future<StoredPresets<T>> Function() load,
    ) async {
      try {
        final stored = await load();
        unread += stored.unread.length;
        return stored.items;
      } on FormatException {
        damaged.add('the damaged $name presets');
        return const [];
      }
    }

    final presets = BackupPresets(
      processor: await all('processor', processor.loadStored),
      channel: await all('channel', const ChannelPresetLibrary().loadStored),
      effect: await all('effect', FxPresetLibrary().loadStored),
      monitor: await all('monitor', const MonitorPresetLibrary().loadStored),
    );
    if (unread > 0) {
      damaged.add(unread == 1 ? '1 damaged preset' : '$unread damaged presets');
    }
    return (presets: presets, damaged: damaged);
  }

  /// Adds them beside the present ones. With [check] it only finds out
  /// whether there is room for all of them.
  Future<void> addTo(
    ProcessorPresetLibrary processors, {
    bool check = false,
  }) => Future.forEach([
    if (processor.isNotEmpty) () => processors.addAll(processor, check: check),
    if (channel.isNotEmpty)
      () => const ChannelPresetLibrary().addAll(channel, check: check),
    if (effect.isNotEmpty) () => FxPresetLibrary().addAll(effect, check: check),
    if (monitor.isNotEmpty)
      () => const MonitorPresetLibrary().addAll(monitor, check: check),
  ], (add) => add());

  Map<String, Object> toJson() => {
    'processor': processor,
    'channel': channel,
    'effect': effect,
    'monitor': monitor,
  };

  static BackupPresets _read(Object? raw) {
    if (raw == null) return const BackupPresets();
    if (raw is! Map<String, dynamic>) throw const FormatException();
    List<T> all<T>(String key, T Function(Map<String, dynamic>) read) => [
      for (final row in _list(raw[key])) read(row),
    ];
    return BackupPresets(
      processor: all('processor', ProcessorPreset.fromJson),
      channel: all('channel', SavedChannelPreset.fromJson),
      effect: all('effect', (row) => FxPreset.fromJson(row)),
      monitor: all('monitor', SavedMonitorPreset.fromJson),
    );
  }
}

/// One file with what this device keeps. It has no password, join code,
/// client name or network address in it.
class BackupFile {
  static const format = 'open-fader-backup';

  /// The first one had mixes only.
  static const version = 2;
  static const maxBytes = 64 * 1024 * 1024;

  final DateTime? createdAt;
  final List<Map<String, dynamic>> mixes;

  /// The shows and snapshots as the engine wrote them.
  final Map<String, dynamic>? library;

  /// The shows that were made without a mixer.
  final List<PreparedCopy> prepared;
  final List<LayoutSetup> layouts;
  final BackupPresets presets;
  const BackupFile({
    this.createdAt,
    this.mixes = const [],
    this.library,
    this.prepared = const [],
    this.layouts = const [],
    this.presets = const BackupPresets(),
  });

  int count(BackupPart part) => switch (part) {
    BackupPart.mixes => mixes.length,
    BackupPart.shows => (library?['shows'] as List?)?.length ?? 0,
    BackupPart.prepared => prepared.length,
    BackupPart.snapshots => (library?['scenes'] as List?)?.length ?? 0,
    BackupPart.layouts => layouts.length,
    BackupPart.presets => presets.count,
  };

  /// The parts that are in it.
  List<BackupPart> get parts => [
    for (final part in BackupPart.values)
      if (count(part) > 0) part,
  ];

  /// The library with only the chosen [parts], or null when none of it is.
  Map<String, dynamic>? libraryOf(Set<BackupPart> parts) {
    final shows = parts.contains(BackupPart.shows);
    final snapshots = parts.contains(BackupPart.snapshots);
    return library == null || !shows && !snapshots
        ? null
        : {
            ...library!,
            if (!shows) 'shows': const [],
            if (!snapshots) 'scenes': const [],
          };
  }

  Uint8List encode() => utf8.encode(
    jsonEncode({
      'format': format,
      'version': version,
      'createdAt': DateTime.now().toIso8601String(),
      'mixes': _withoutPrivate(mixes),
      'library': ?library,
      'prepared': prepared,
      'layouts': layouts,
      'presets': presets,
    }),
  );

  /// Throws a [StateError] that says what is wrong with the file.
  static BackupFile parse(List<int> bytes) {
    Object? data;
    try {
      data = jsonDecode(utf8.decode(bytes));
    } on FormatException {
      data = null;
    }
    // The first files of all had no name for their format.
    if (data is! Map<String, dynamic> ||
        (data['format'] ?? format) != format ||
        data['mixes'] is! List) {
      throw StateError('Choose an OpenFader backup.');
    }
    if (data['version'] case final int made when made > version) {
      throw StateError('This backup was made by a newer OpenFader.');
    }
    try {
      final mixes = _list(data['mixes']).toList();
      if (mixes.any((mix) => LocalMixStore.validateMix(mix).mix == null)) {
        throw const FormatException();
      }
      final library = data['library'];
      if (library != null) {
        if (library is! Map<String, dynamic>) throw const FormatException();
        for (final key in const ['scenes', 'shows']) {
          if (_list(library[key]).any((row) => row['name'] is! String)) {
            throw const FormatException();
          }
        }
      }
      final rows = _list(data['layouts']).toList();
      final layouts = LayoutSetup.decodeAll(jsonEncode(rows));
      if (layouts.length != rows.length ||
          layouts.any((setup) => setup.file == null)) {
        throw const FormatException();
      }
      return BackupFile(
        createdAt: DateTime.tryParse('${data['createdAt']}')?.toLocal(),
        mixes: mixes,
        library: library as Map<String, dynamic>?,
        prepared: [
          for (final row in _list(data['prepared'])) PreparedCopy.fromJson(row),
        ],
        layouts: layouts,
        presets: BackupPresets._read(data['presets']),
      );
    } on FormatException {
      throw StateError('This backup is damaged.');
    }
  }

  /// Null when nothing was chosen.
  static Future<BackupFile?> pick() async {
    // Some phones do not know the type of the file, so any file can be
    // chosen and is checked here.
    final file = await openDialog(
      () => FilePicker.pickFile(dialogTitle: 'Open backup'),
    );
    if (file == null) return null;
    final buffer = BytesBuilder();
    await for (final chunk in file.readAsByteStream()) {
      if (buffer.length + chunk.length > maxBytes) {
        throw StateError('This file is too large for a backup.');
      }
      buffer.add(chunk);
    }
    return parse(buffer.takeBytes());
  }

  /// Throws [MixExportCancelled] when the person closed the dialog.
  Future<void> save() {
    final bytes = encode();
    if (bytes.length > maxBytes) {
      throw StateError('This backup is too large. Export some mixes alone.');
    }
    final now = DateTime.now().toIso8601String().substring(0, 10);
    return LocalMixStore.exportFile(
      'Save backup',
      'OpenFader backup $now.json',
      bytes,
    );
  }

  static const _private = {
    'address',
    'addr',
    'host',
    'ip',
    'password',
    'passcode',
    'pin',
    'token',
    'joincode',
    'client',
    'clientname',
  };

  /// Mixes are files from elsewhere, so nobody knows what else is in them.
  static Object? _withoutPrivate(Object? value) => switch (value) {
    Map() => {
      for (final MapEntry(:key, :value) in value.entries)
        if (!_private.contains('$key'.replaceAll('_', '').toLowerCase()))
          key: _withoutPrivate(value),
    },
    List() => [for (final item in value) _withoutPrivate(item)],
    _ => value,
  };
}

Iterable<Map<String, dynamic>> _list(Object? raw) {
  if (raw == null) return const [];
  if (raw is! List || raw.any((row) => row is! Map<String, dynamic>)) {
    throw const FormatException();
  }
  return raw.cast<Map<String, dynamic>>();
}

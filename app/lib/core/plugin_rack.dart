import 'package:flutter/foundation.dart';

import 'recorder_error.dart';

/// The plugins on the channels of one recording, or of the inputs, as the
/// audio host tells them. Every field is checked when it is read.

String _text(Object? value) => value is String ? value.trim() : '';

String? _message(Object? value) {
  final text = _text(value);
  return text.isEmpty ? null : text;
}

String? _trouble(Object? value) {
  final text = _text(value);
  return text.isEmpty ? null : pluginError(text);
}

int _count(Object? value) =>
    value is num && value.isFinite && value > 0 ? value.toInt() : 0;

double _amount(Object? value) =>
    value is num && value.isFinite && value > 0 ? value.toDouble() : 0;

double _share(Object? value) => _amount(value).clamp(0.0, 1.0);

/// The entries of [value] that [read] understands.
List<T> readAll<T extends Object>(Object? value, T? Function(Map) read) => [
  if (value is List)
    for (final entry in value)
      if (entry is Map) ?read(entry),
];

/// What the plugins are loaded for: a recording, or the live inputs.
@immutable
class PluginScope {
  /// The recording. Null for the inputs.
  final String? take;
  const PluginScope.inputs() : take = null;
  const PluginScope.recording(String this.take);

  static PluginScope? read(Object? value) {
    if (value == 'live') return const PluginScope.inputs();
    final take = value is Map ? value['take'] : null;
    return take is String && take.isNotEmpty
        ? PluginScope.recording(take)
        : null;
  }

  Object get json => take == null ? 'live' : {'take': take};

  @override
  bool operator ==(Object other) => other is PluginScope && other.take == take;
  @override
  int get hashCode => take.hashCode;
}

@immutable
class PluginRef {
  final String format, id, name, vendor;
  const PluginRef({
    required this.format,
    required this.id,
    required this.name,
    this.vendor = '',
  });

  static PluginRef? read(Object? value) {
    if (value is! Map) return null;
    final id = _text(value['id']), format = _text(value['format']);
    if (id.isEmpty || format.isEmpty) return null;
    final name = _text(value['name']);
    return PluginRef(
      format: format,
      id: id,
      name: name.isEmpty ? 'Plugin without a name' : name,
      vendor: _text(value['vendor']),
    );
  }

  String get formatLabel => format.toUpperCase();

  /// Who made it, and its format.
  String get detail => [if (vendor.isNotEmpty) vendor, formatLabel].join(', ');

  /// The same plugin, whatever it is called now.
  String get key => '$format $id';

  @override
  bool operator ==(Object other) =>
      other is PluginRef &&
      other.format == format &&
      other.id == id &&
      other.name == name &&
      other.vendor == vendor;
  @override
  int get hashCode => Object.hash(format, id, name, vendor);
}

/// One plugin in a chain.
@immutable
class PluginSlot {
  final String id;
  final PluginRef plugin;
  final bool bypassed, missing, loaded, hasWindow, windowOpen;
  final String? error;

  /// In samples.
  final int delay;

  /// Grows with every change that did not come from this app. No part of what
  /// a chain shows.
  final int edited;
  const PluginSlot({
    required this.id,
    required this.plugin,
    required this.bypassed,
    required this.missing,
    required this.loaded,
    required this.hasWindow,
    required this.windowOpen,
    required this.error,
    required this.delay,
    required this.edited,
  });

  static PluginSlot? read(Map value) {
    final id = _text(value['slot']);
    final plugin = PluginRef.read(value['plugin']);
    if (id.isEmpty || plugin == null) return null;
    return PluginSlot(
      id: id,
      plugin: plugin,
      bypassed: value['bypass'] == true,
      missing: value['missing'] == true,
      loaded: value['loaded'] == true,
      hasWindow: value['has_window'] == true,
      windowOpen: value['window_open'] == true,
      error: _trouble(value['error']),
      delay: _count(value['latency']),
      edited: _count(value['edited']),
    );
  }

  @override
  bool operator ==(Object other) =>
      other is PluginSlot &&
      other.id == id &&
      other.plugin == plugin &&
      other.bypassed == bypassed &&
      other.missing == missing &&
      other.loaded == loaded &&
      other.hasWindow == hasWindow &&
      other.windowOpen == windowOpen &&
      other.error == error &&
      other.delay == delay;
  @override
  int get hashCode => Object.hash(
    id,
    plugin,
    bypassed,
    missing,
    loaded,
    hasWindow,
    windowOpen,
    error,
    delay,
  );
}

enum PluginChainState { starting, ready, replaced, off, unknown }

/// The plugins of one channel, or of a pair.
@immutable
class PluginChain {
  final String id;

  /// Counted from 0.
  final List<int> channels;
  final bool on;
  final PluginChainState state;
  final String? error;
  final int delay;
  final double delayMs;
  final List<PluginSlot> slots;
  const PluginChain({
    required this.id,
    required this.channels,
    required this.on,
    required this.state,
    required this.error,
    required this.delay,
    required this.delayMs,
    required this.slots,
  });

  static PluginChain? read(Map value) {
    final id = _text(value['id']);
    final channels = [
      if (value['channels'] case final List list)
        for (final channel in list)
          if (channel is int && channel >= 0) channel,
    ];
    if (id.isEmpty || channels.isEmpty) return null;
    return PluginChain(
      id: id,
      channels: channels,
      on: value['on'] == true,
      state:
          PluginChainState.values.asNameMap()[value['state']] ??
          PluginChainState.unknown,
      error: _trouble(value['error']),
      delay: _count(value['latency']),
      delayMs: _amount(value['latency_ms']),
      slots: readAll(value['slots'], PluginSlot.read),
    );
  }

  bool get paired => channels.length > 1;

  /// [slot] has stopped or does not answer, so starting it again can help.
  bool hangs(PluginSlot slot) =>
      !slot.missing &&
      (state == PluginChainState.replaced ||
          error != null ||
          slot.error != null);

  /// Something here needs attention.
  bool get troubled =>
      state == PluginChainState.replaced ||
      error != null ||
      slots.any((slot) => slot.missing || slot.error != null);

  @override
  bool operator ==(Object other) =>
      other is PluginChain &&
      other.id == id &&
      other.on == on &&
      other.state == state &&
      other.error == error &&
      other.delay == delay &&
      other.delayMs == delayMs &&
      listEquals(other.channels, channels) &&
      listEquals(other.slots, slots);
  @override
  int get hashCode => Object.hash(
    id,
    on,
    state,
    error,
    delay,
    delayMs,
    Object.hashAll(channels),
    Object.hashAll(slots),
  );
}

@immutable
class PluginScanFailure {
  final String name, path, reason;
  const PluginScanFailure(this.name, this.path, this.reason);

  static PluginScanFailure? read(Map value) {
    final path = _text(value['path']), name = _text(value['name']);
    if (path.isEmpty && name.isEmpty) return null;
    final reason = _text(value['reason']);
    return PluginScanFailure(
      name.isEmpty ? path : name,
      path,
      pluginError(reason, fallback: 'It could not be loaded.'),
    );
  }

  @override
  bool operator ==(Object other) =>
      other is PluginScanFailure &&
      other.name == name &&
      other.path == path &&
      other.reason == reason;
  @override
  int get hashCode => Object.hash(name, path, reason);
}

@immutable
class PluginScan {
  final bool running;
  final int done, total, found;
  final List<PluginScanFailure> failed;
  const PluginScan({
    this.running = false,
    this.done = 0,
    this.total = 0,
    this.found = 0,
    this.failed = const [],
  });

  factory PluginScan.read(Object? value) => value is! Map
      ? const PluginScan()
      : PluginScan(
          running: value['running'] == true,
          done: _count(value['done']),
          total: _count(value['total']),
          found: _count(value['found']),
          failed: readAll(value['failed'], PluginScanFailure.read),
        );

  @override
  bool operator ==(Object other) =>
      other is PluginScan &&
      other.running == running &&
      other.done == done &&
      other.total == total &&
      other.found == found &&
      listEquals(other.failed, failed);
  @override
  int get hashCode =>
      Object.hash(running, done, total, found, Object.hashAll(failed));
}

/// A folder that is searched for plugins. The usual ones of the system are
/// always there; [own] ones were added by hand.
@immutable
class PluginFolder {
  final String path;
  final bool own;
  const PluginFolder(this.path, {required this.own});

  static PluginFolder? read(Map value) {
    final path = _text(value['path']);
    return path.isEmpty ? null : PluginFolder(path, own: value['own'] == true);
  }

  @override
  bool operator ==(Object other) =>
      other is PluginFolder && other.path == path && other.own == own;
  @override
  int get hashCode => Object.hash(path, own);
}

@immutable
class PluginRack {
  final bool available;
  final int revision;

  /// Null when the host names something this app does not know.
  final PluginScope? scope;
  final PluginScan scan;
  final List<PluginChain> chains;
  final double delayMs, load;

  /// Null for a host that does not tell them.
  final List<PluginFolder>? folders;

  /// The channels with plugins of every recording and of the inputs, also of
  /// those that are not loaded. Null for a host that does not tell them.
  final Map<PluginScope, Set<int>>? racks;

  /// Something is wrong with the saved plugins.
  final String? problem;

  /// What the next step back or forward is.
  final String? undo, redo;
  const PluginRack({
    this.available = false,
    this.revision = 0,
    this.scope,
    this.scan = const PluginScan(),
    this.chains = const [],
    this.delayMs = 0,
    this.load = 0,
    this.folders,
    this.racks,
    this.problem,
    this.undo,
    this.redo,
  });

  static PluginRack? read(Object? value) {
    if (value is! Map || value['available'] is! bool) return null;
    final total = value['total'] is Map ? value['total'] as Map : const {};
    return PluginRack(
      available: value['available'] == true,
      revision: _count(value['revision']),
      scope: PluginScope.read(value['scope']),
      scan: PluginScan.read(value['scan']),
      chains: readAll(value['chains'], PluginChain.read),
      delayMs: _amount(total['latency_ms']),
      load: _amount(total['load']),
      folders: value['folders'] is List
          ? readAll(value['folders'], PluginFolder.read)
          : null,
      racks: switch (value['racks']) {
        final Map racks => {
          for (final MapEntry(key: scope, value: channels) in racks.entries)
            if (scope is String && scope.isNotEmpty && channels is List)
              scope == 'live'
                  ? const PluginScope.inputs()
                  : PluginScope.recording(scope): {
                for (final channel in channels)
                  if (channel is int && channel >= 0) channel,
              },
        },
        _ => null,
      },
      problem: _trouble(value['problem']),
      undo: _message(value['undo']),
      redo: _message(value['redo']),
    );
  }

  PluginChain? chainOn(int channel) =>
      chains.where((chain) => chain.channels.contains(channel)).firstOrNull;

  PluginSlot? slot(String id) => chains
      .expand((chain) => chain.slots)
      .where((slot) => slot.id == id)
      .firstOrNull;

  /// Whether a screen shows the same for both. The load moves all the time and
  /// has a listener of its own.
  bool looksLike(PluginRack other) =>
      other.available == available &&
      other.scope == scope &&
      other.scan == scan &&
      other.delayMs == delayMs &&
      other.problem == problem &&
      other.undo == undo &&
      other.redo == redo &&
      listEquals(other.chains, chains) &&
      listEquals(other.folders, folders) &&
      sameRacks(other.racks, racks);
}

bool sameRacks(Map<PluginScope, Set<int>>? a, Map<PluginScope, Set<int>>? b) =>
    a == null || b == null
    ? a == b
    : a.length == b.length &&
          a.entries.every((rack) => setEquals(rack.value, b[rack.key]));

enum PluginPresetKind { plugin, chain }

@immutable
class PluginPreset {
  final String id, name;
  final PluginPresetKind kind;

  /// The names of the plugins in it.
  final List<String> plugins;
  const PluginPreset(this.id, this.name, this.kind, this.plugins);

  static PluginPreset? read(Map value) {
    final id = _text(value['id']);
    final kind = PluginPresetKind.values.asNameMap()[value['kind']];
    if (id.isEmpty || kind == null) return null;
    final name = _text(value['name']);
    return PluginPreset(
      id,
      name.isEmpty ? 'Preset without a name' : name,
      kind,
      [
        if (value['plugins'] case final List names)
          for (final name in names)
            if (name is String && name.trim().isNotEmpty) name.trim(),
      ],
    );
  }
}

/// One parameter. Its value and text change in place while it is moved.
class PluginParam {
  final int id;
  final String name, group;
  final double initial;

  /// Steps between 0 and 1. 0 is continuous, 1 is a switch.
  final int steps;

  /// The text of each step, from 0 to 1. Empty where the host does not tell
  /// them or there are too many to choose from.
  final List<String> choices;
  final bool readOnly;
  final ValueNotifier<double> value;

  /// The value as the plugin writes it.
  final ValueNotifier<String> text;
  PluginParam({
    required this.id,
    required this.name,
    required this.group,
    required this.initial,
    required this.steps,
    this.choices = const [],
    required this.readOnly,
    required double value,
    required String text,
  }) : value = ValueNotifier(value),
       text = ValueNotifier(text);

  static PluginParam? read(Map value) {
    final id = value['id'];
    // Newer hosts may name the ones that a plugin keeps to itself.
    if (id is! int || id < 0 || value['hidden'] == true) return null;
    final name = _text(value['name']);
    final steps = _count(value['steps']);
    return PluginParam(
      id: id,
      name: name.isEmpty ? 'Parameter $id' : name,
      group: _text(value['group']),
      initial: _share(value['default']),
      steps: steps,
      choices: _choices(value['choices'], steps),
      readOnly: value['read_only'] == true,
      value: _share(value['value']),
      text: _text(value['text']),
    );
  }

  static const _mostSteps = 24;

  /// All of them or none: a list with gaps could set something else.
  static List<String> _choices(Object? value, int steps) {
    if (steps < 2 || steps > _mostSteps) return const [];
    if (value is! List || value.length != steps + 1) return const [];
    final names = [for (final name in value) _text(name)];
    return names.contains('') ? const [] : names;
  }

  bool get isSwitch => steps == 1;

  /// The place of [value] in [choices].
  int stepOf(double value) => (snap(value) * steps).round();

  /// The nearest value it can have.
  double snap(double value) {
    final share = value.isFinite ? value.clamp(0.0, 1.0) : initial;
    return steps == 0 ? share : (share * steps).round() / steps;
  }

  bool sameControl(PluginParam other) =>
      other.id == id &&
      other.name == name &&
      other.group == group &&
      other.initial == initial &&
      other.steps == steps &&
      listEquals(other.choices, choices) &&
      other.readOnly == readOnly;
}

/// What a mixer looked like when it was last read. The app shows it when it
/// starts, until the mixer is read, and after a lost connection where the open
/// page could not be kept as a picture. Nothing in it reaches a mixer: its
/// store has no engine behind it.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter/widgets.dart' show WidgetsBinding;

import '../core/output_geq.dart';
import '../core/timings.dart';
import '../engine.dart';
import '../mixer/controller.dart';
import '../mixer/surface_layout.dart' show BarItem;
import '../settings/last_views.dart';
import '../settings/prefs.dart';
import '../state/app_store.dart';
import 'personal_mix_store.dart';

const _version = 1;

/// Answers with the saved frames once and drops every command.
class _LastViewEngine implements LastKnownEngine {
  _LastViewEngine(this._frames);
  List<String> _frames;

  @override
  Future<String> boot() async => '';
  @override
  Future<void> cmd(String clientId, String json) async {}
  @override
  Future<List<Object>> poll(String clientId, int cap) async {
    final frames = _frames;
    _frames = const [];
    return frames;
  }

  @override
  Future<Uint8List> pollBinary(String clientId, int cap) async => Uint8List(0);
  @override
  Future<void> resync(String clientId) async {}
}

/// The channel layout. A view of another layout is not shown.
String _layout(Iterable<Map<String, dynamic>> topology) => jsonEncode([
  for (final family in topology)
    [family['kind'], family['first'], family['count'], family['strip_keys']],
]);

/// Keeps the frames that describe a mixer, to show them again later.
class LastViewRecorder {
  LastViewRecorder(this.app, {this.joined = false}) {
    app.onFrame = _observe;
  }
  final AppStore app;

  /// Whether a host decides what this device may do. Without its answer there
  /// is no view.
  final bool joined;

  /// The keys that the bar leaves out on this device and for this mixer.
  Set<BarItem> Function()? absentKeys;

  static const _once = {
    'sync_epoch', 'link', 'info', 'caps', 'state', 'main', 'fx',
    'destination_controls', 'group_mutes',
  };

  /// Who this device is to its host, and what it may do. The view shows no
  /// more than that. It outlives the connection to one mixer.
  static const _rights = {'you', 'client_policy'};
  static const _numbered = {'bus', 'subgroup', 'master', 'mute_group',
    'mute_group_name'};

  static const _unseen = {
    'routing', 'input_insert', 'output_monitor', 'midi_setup', 'key_listen',
  };

  final _frames = <String, Map<String, dynamic>>{};

  /// The view when the connection was lost. Only a mixer that was read to the
  /// end is worth keeping for the next start.
  ({String view, bool complete})? lost;
  bool _levels = false, _complete = false;

  void dispose() => app.onFrame = null;

  void _observe(Map<String, dynamic> e) {
    final type = e['type'];
    if (type is! String) return;
    if (type == 'load_progress') {
      final at = LoadProgress.read(e);
      _levels = _levels || at.levelsReady;
      _complete = _complete || at.finished;
      return;
    }
    final link = _frames['link'];
    // The first one only ends what a new client gets.
    final epoch = _frames['sync_epoch']?['epoch'];
    if (type == 'link' && e['state'] != 'connected' && link != null ||
        type == 'sync_epoch' && epoch != null && e['epoch'] != epoch) {
      // The engine drops its values on this frame.
      final view = _levels ? _capture() : null;
      if (view != null) lost = (view: view, complete: _complete);
      _levels = _complete = false;
      if (type == 'sync_epoch') {
        _frames.removeWhere((type, _) => !_rights.contains(type));
      }
      if (type == 'link') _frames.remove('link');
    }
    if (type == 'link' && e['state'] != 'connected') return;
    if (type == 'destination_controls') {
      _frames[type] = _keepKnown(_frames[type], e);
    } else if (type == 'destination_changes') {
      final whole = _frames['destination_controls'];
      final before = whole?['controls'];
      if (whole != null &&
          before is List &&
          before.length == e['count'] &&
          whole['epoch'] == e['epoch']) {
        final controls = before.toList();
        for (final row in e['rows'] as List) {
          if (row case [final int at, final Map data]) controls[at] = data;
        }
        _frames['destination_controls'] = _keepKnown(whole, {
          ...whole,
          'controls': controls,
        });
      }
    } else if (_once.contains(type) || _rights.contains(type)) {
      _frames[type] = type == 'link' ? (Map.of(e)..remove('silent')..remove('unread')) : e;
    } else if (_numbered.contains(type)) {
      final number = e['bus'] ?? e['group'] ?? e['index'] ?? e['id'] ?? e['key'];
      _frames['$type $number'] = e;
    }
  }

  /// The engine takes back values that a silent mixer does not renew, some
  /// time before the connection counts as lost. The view shows the last ones.
  static Map<String, dynamic> _keepKnown(
    Map<String, dynamic>? before,
    Map<String, dynamic> e,
  ) {
    final rows = e['controls'], old = before?['controls'];
    bool known(Object? row) => row is Map && row['authority'] != null;
    if (rows is! List || old is! List || rows.every(known)) return e;
    final last = {
      for (final row in old)
        if (known(row)) ((row as Map)['target'], row['id']): row,
    };
    return {
      ...e,
      'controls': [
        for (final row in rows)
          if (row is Map && !known(row))
            last[(row['target'], row['id'])] ?? row
          else
            row,
      ],
    };
  }

  /// Null until the whole mixer has been read.
  String? capture() => _complete ? _capture() : null;

  String? _capture() {
    final engine = app.engine;
    final link = _frames['link'], caps = _frames['caps'];
    if (link == null || caps == null || engine.noMixer ||
        engine.linkIp.isEmpty || engine.params.isEmpty ||
        joined && (engine.clientPolicy?.waiting == true ||
            _frames['client_policy']?['id'] != engine.clientId)) {
      return null;
    }
    // The mixer page draws none of this, and it is most of what a mixer sends.
    final shown = Map.of(caps)
      ..remove('factory_processor_presets')
      ..remove('routing');
    if (caps['fx'] case {'types': final List types} && final Map fx) {
      shown['fx'] = {
        ...fx,
        'types': [
          for (final type in types)
            if (type is Map) {...type, 'params': const []},
        ],
      };
    }
    final frames = {..._frames, 'caps': shown};
    if (_frames['destination_controls'] case {
      'controls': final List controls,
    } && final frame) {
      frames['destination_controls'] = {
        ...frame,
        'controls': [
          for (final control in controls)
            if (control is Map &&
                !_unseen.contains(control['surface']) &&
                !isOutputGeqBand(control['surface'], control['id']))
              control,
        ],
      };
    }
    // The state or the caps name the driver, which starts a new session. A
    // mixer that was not read to the end has no state yet.
    const first = [
      ..._rights, 'sync_epoch', 'state', 'caps', 'link', 'info',
    ];
    return [
      jsonEncode({
        'version': _version,
        'addr': engine.linkIp,
        'driver': engine.driver,
        'model': engine.model,
        'layout': _layout(engine.topology),
        'bank': app.bank,
        'mix': app.selectedMixId,
        'console': engine.consoleName,
        'absent': [
          for (final item in absentKeys?.call() ?? const <BarItem>{}) item.name,
        ],
        'names': {
          for (final strip in engine.strips)
            if (engine.valueKnown(strip.ch, 'name')) strip.key: strip.name,
        },
      }),
      for (final type in first)
        if (frames[type] case final frame?) jsonEncode(frame),
      for (final MapEntry(key: ch, value: values) in engine.params.entries)
        jsonEncode({
          'type': 'params',
          'ch': ch,
          // Never taken from memory, not even to look at.
          'values': Map.of(values)..remove('phantom'),
        }),
      for (final MapEntry(key: type, value: frame) in frames.entries)
        if (!first.contains(type)) jsonEncode(frame),
    ].join('\n');
  }
}

/// A saved view with stores of its own, ready to be drawn.
class LastView {
  LastView._(
    this.store,
    this._driver,
    this._model,
    this._layoutKey,
    this.absent,
  )
    : mixer = MixerController(store),
      personal = ShellPersonalMixStore(store);

  final AppStore store;
  final MixerController mixer;
  final ShellPersonalMixStore personal;

  /// The keys that the bar left out.
  final Set<BarItem> absent;
  final String _driver;
  final String _model;
  final String _layoutKey;

  /// The view to open the app with, if the last mixer is connected again.
  static Future<LastView?> openLast() async {
    final prefs = PrefsService.instance;
    final addr = prefs.lastMixerAddr;
    if (!prefs.reconnectLast || !prefs.reconnectArmed || addr.isEmpty) {
      return null;
    }
    final role = prefs.lastRole(addr);
    // Without a role the user has to choose one first.
    if (role.isEmpty) return null;
    final text = await LastViews.read(addr);
    if (text == null) return null;
    final view = await open(text, role: role, keepSelection: true);
    Timings.mark('last-view-ready');
    return view;
  }

  /// The names in a saved view, without opening it.
  static KnownNames? names(String text) {
    try {
      final end = text.indexOf('\n');
      final head = jsonDecode(end < 0 ? text : text.substring(0, end));
      return (
        addr: head['addr'] as String,
        driver: head['driver'] as String,
        model: head['model'] as String,
        console: head['console'] as String,
        names: Map<String, String>.from(head['names'] as Map),
      );
    } catch (_) {
      return null; // Written by another version, or damaged.
    }
  }

  static Future<LastView?> open(
    String text, {
    required String role,
    bool keepSelection = false,
  }) async {
    AppStore? store;
    try {
      final lines = const LineSplitter().convert(text);
      final head = jsonDecode(lines.first) as Map<String, dynamic>;
      if (head['version'] != _version) return null;
      store = AppStore(_LastViewEngine(lines.sublist(1)), '');
      await store.pollMeters();
      if (store.engine.strips.isEmpty || !store.engine.capsReady) {
        store.dispose();
        return null;
      }
      if (keepSelection) {
        store.setBank(head['bank'] as String);
        store.selectBus(head['mix'] as String);
      }
      final view = LastView._(
        store,
        head['driver'] as String,
        head['model'] as String,
        head['layout'] as String,
        switch (head['absent']) {
          final List names => {
            for (final item in BarItem.values)
              if (names.contains(item.name)) item,
          },
          _ => const {BarItem.talkback, BarItem.monitor, BarItem.recorder},
        },
      );
      if (role == 'front') return view;
      final choice = view.personal.choices
          .where((choice) => choice.id == role)
          .firstOrNull;
      if (choice != null && view.personal.enter(choice)) return view;
      view.dispose();
      return null;
    } catch (_) {
      // Written by another version, or damaged. The mixer is read as usual.
      return null;
    }
  }

  /// Whether the mixer that answers may be another one than this. Until one
  /// answers, the engine describes its offline mixer.
  bool contradicts(EngineState engine) =>
      engine.connected &&
      !engine.noMixer &&
      (engine.driver != _driver ||
          engine.capsReady && _layout(engine.topology) != _layoutKey ||
          engine.model.isNotEmpty &&
              _model.isNotEmpty &&
              engine.model != _model);

  void dispose() {
    mixer.dispose();
    store.dispose();
  }

  /// Once the page that shows it is gone.
  Future<void> disposeLater() async {
    final binding = WidgetsBinding.instance;
    await binding.endOfFrame;
    await binding.endOfFrame;
    dispose();
  }
}

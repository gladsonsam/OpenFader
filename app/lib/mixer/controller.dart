import 'dart:async';
import 'dart:convert';

import 'package:flutter/foundation.dart';

import '../engine.dart';
import '../core/channel_name.dart';
import '../core/mixer_provider_policy.dart';
import '../core/monitor_group.dart';
import '../core/output_meters.dart' show MeterReduction;
import '../core/access_limits.dart';
import '../screens/channel.dart' show ChannelTab;
import '../core/channel_views.dart'
    show
        ParameterStep,
        ParameterStepValues,
        parameterRange,
        parameterStep;
import '../settings/prefs.dart';
import '../state/app_store.dart';
import '../u4law.dart';
import '../core/control_reset.dart';
import 'design.dart';
import 'mixer_layers.dart';
import 'store.dart' show CustomMixerView;
import 'musician_layout.dart';
import 'pan_control.dart';

part 'midi_controls.dart';
part 'musician_controls.dart';
part 'linked_members.dart';

enum MixerDestination {
  meters,
  channel,
  scenes,
  fx,
  routing,
  connect,
  settings,
  debug,
}

/// The preamp values on a strip.
typedef PreampReading = ({
  List<double>? range,
  num? gain,
  bool? phantom,
  bool waiting,
});

enum MixerReadoutControl { volume, pan, gain }

/// A single live, relative fine gesture. A null result cancels the gesture.
typedef FineFaderMove = double? Function(double travel, {bool? nudge});

typedef MixerReadoutFocus = ({String? key, MixerReadoutControl control});
typedef MonitorSpill = ({MonitorGroupMenu menu, MonitorGroup group});

/// Immutable strip input shared by phone/tablet/desktop. Meter notifications
/// are independent of control snapshots and go straight to the meter painter.
class MixerChannel {
  final String key, name, number;
  final int? channel;

  /// Legacy simulation processing fixture index; never icon identity.
  final int artwork;
  final ChannelColorChoice? colorChoice;
  final ResolvedChannelIcon icon;
  final double fader, pan;
  final bool muted, solo, selected, master;
  final ValueListenable<double> meter;
  final ValueListenable<MeterReduction?>? reduction;
  final Map<String, Object> params;

  /// The strip whose EQ curve the preview draws; null without a preview.
  final int? eqStrip;

  /// Why a saved channel cannot be used on this mixer. Its strip shows this
  /// instead of controls.
  final String? unavailable;
  const MixerChannel({
    required this.key,
    required this.name,
    required this.number,
    required this.channel,
    required this.artwork,
    this.colorChoice,
    this.icon = const ResolvedChannelIcon(
      ChannelIconSelection.followProvider(),
    ),
    required this.fader,
    required this.pan,
    required this.muted,
    required this.solo,
    required this.selected,
    required this.master,
    required this.meter,
    this.reduction,
    required this.params,
    this.eqStrip,
    this.unavailable,
  });
  String get levelLabel => '${fmtDb(fader)} dB';

  bool get showsArtwork => icon.selection.kind != ChannelIconKind.none;
}

/// One controller for a session, retained by AppShell across page navigation.
/// It adapts AppStore; it does not own a second poll loop or engine state.
class MixerController extends ChangeNotifier {
  final AppStore store;
  late final MidiControls midi = MidiControls._(this);
  String? _selectedKey;
  String? _monitorKey;

  bool _isPinned(String key) =>
      PrefsService.instance.surface(mixerScope).pins.contains(key) &&
      store.accessTargetAllowed(key) &&
      store.engine.strips.any(
        (s) => s.key == key && store.isMixerStripVisible(s),
      );

  MixerChannel? get monitorSelection {
    if (_monitorKey == 'master') return masterFor(personalMix: true);
    final roster = _monitorSources;
    final source =
        roster.where((s) => s.key == _monitorKey).firstOrNull ??
        roster.firstOrNull;
    return source == null
        ? null
        : _channel(source, selected: true, monitor: true);
  }

  final _heldFaderPointers = <int>{};
  final faderTouchActive = ValueNotifier<bool>(false);

  void setFaderHeld(int pointer, bool held) {
    if (_disposed) return;
    if (held) {
      _heldFaderPointers.add(pointer);
    } else {
      _heldFaderPointers.remove(pointer);
    }
    faderTouchActive.value = _heldFaderPointers.isNotEmpty;
  }

  /// Readout focus is independent of strip selection. Focus changes rebuild
  /// only the toolbar; control writes retain their existing store behavior.
  final readoutFocus = ValueNotifier<MixerReadoutFocus>(_noFocus);

  MixerChannel? get readoutChannel {
    final key = readoutFocus.value.key;
    if (key == 'master') return master;
    for (final strip in _selectionStrips) {
      if (strip.key == key) return _channel(strip);
    }
    return selected;
  }

  void focusReadout(MixerChannel ch, MixerReadoutControl control) {
    readoutFocus.value = (key: ch.key, control: control);
  }

  static const MixerReadoutFocus _noFocus =
      (key: null, control: MixerReadoutControl.volume);

  int _page = 0;
  int _pageSize = 8;

  /// Restore is idempotent per connection session. The scoped selection is
  /// applied only after the provider advertises its banks/views, so a slow
  /// handshake cannot overwrite the saved choice with a premature fallback.
  String? _restoredSelectionToken;
  bool _restoringSelection = false;
  bool _sanitizingSelection = false;

  /// Horizontal scroll offset, retained across tab switches so returning
  /// home lands on the same mixer view.
  double scrollOffset = 0;
  bool _disposed = false;
  String _driver;
  MixerController(this.store) : _driver = store.engine.driver {
    _memberSession = (store.engine.driver, store.connectionEpoch);
    store.addListener(_changed);
    PrefsService.instance.addListener(_layersChanged);
    _maybeRestoreSelection();
  }
  bool get demo => store.engine.driver == 'sim';
  bool get connected => store.engine.connected;
  String get connectionDisplayName {
    final model = store.engine.model.trim();
    // Use the identity reported by the provider. One protocol can serve
    // consoles from multiple manufacturers; the UI cannot infer a make.
    return model.isEmpty ? 'Mixer' : model;
  }

  String? get sendsOnFadersBusName =>
      store.sendsOnFaders ? store.masterName : null;

  String get mixerScope => store.mixerScope;

  String get error => store.mixerBanner;
  int get page => _page;
  int get pageSize => _pageSize;
  List<int>? _linkedPair(int channel) {
    final members = store.mixerFaderScope(channel)?.members;
    return members != null && members.length > 1 ? members : null;
  }

  final _secondMembers = <(String, String)>{};
  final _spillSeconds = <(String, String)>{};
  late (String, int) _memberSession;

  MonitorSpill? _spill;
  MonitorSpill? get spill => _spill;
  ({String? key, MixerReadoutFocus focus, int page, String bank, String layer})?
      _beforeSpill;
  Iterable<Strip> get _pageStrips => _effectiveStrips
      .skip(_page * effectivePageSize)
      .take(effectivePageSize);

  // A custom tile arrangement binds its controls independently of paging.
  Iterable<Strip> get _selectionStrips =>
      musicianLayout == null ? _pageStrips : _effectiveStrips;

  void _alignPageSelection() {
    // A lost connection empties the surface. Keep the operator's place.
    if (store.engine.strips.isEmpty) return;
    if (_page >= pageCount) _page = 0;
    final visible = _selectionStrips;
    bool present(String? key) =>
        key == 'master' ||
        (key != null && _isPinned(key)) ||
        visible.any((strip) => strip.key == key);
    if (!present(_selectedKey)) _selectedKey = visible.firstOrNull?.key;
    final focusKey = readoutFocus.value.key;
    if (focusKey != null && !present(focusKey)) {
      readoutFocus.value =
          (key: _selectedKey, control: MixerReadoutControl.volume);
    }
  }

  bool _spillAvailable(MonitorSpill entry) {
    if (!store.monitorGroupsCurrent(entry.menu) ||
        !entry.menu.complete(entry.group.strips)) {
      return false;
    }
    try {
      return store.monitorGroups(entry.menu).any(entry.group.matches) &&
          entry.group.strips.every(
              (key) => store.monitorMemberAvailable(entry.menu, key));
    } on MonitorGroupException {
      return false;
    }
  }

  /// A spill temporarily overrides the layer and bank without writing
  /// either preference. Never drop an unavailable member from the group.
  bool startSpill(MonitorSpill entry) {
    if (!_spillAvailable(entry)) return false;
    _beforeSpill ??= (
      key: _selectedKey,
      focus: readoutFocus.value,
      page: _page,
      bank: store.bank,
      layer: activeLayer.id,
    );
    _spill = entry;
    _spillSeconds.clear();
    _page = 0;
    _selectedKey = entry.menu.levelScope(entry.group.strips.first).first;
    readoutFocus.value = (key: _selectedKey, control: MixerReadoutControl.volume);
    notifyListeners();
    return true;
  }

  void _restoreSpill() {
    final previous = _beforeSpill;
    _spill = null;
    _spillSeconds.clear();
    _beforeSpill = null;
    if (previous == null) return;
    _selectedKey = previous.key;
    _page = previous.page < pageCount ? previous.page : 0;
    final keys = {'master', for (final s in _selectionStrips) s.key};
    _selectedKey = keys.contains(previous.key)
        ? previous.key : channels.firstOrNull?.key;
    readoutFocus.value = keys.contains(previous.focus.key)
        ? previous.focus
        : (key: null, control: MixerReadoutControl.volume);
  }

  void endSpill() {
    if (_spill == null) return;
    _restoreSpill();
    notifyListeners();
  }

  void _checkSpill() {
    final entry = _spill;
    if (entry != null &&
        (_beforeSpill?.bank != store.bank ||
            _beforeSpill?.layer != activeLayer.id ||
            !_spillAvailable(entry))) {
      _restoreSpill();
    }
  }

  /// Stereo-link collapse: a linked secondary drops out only when its
  /// primary is also among [present].
  List<Strip> _collapseLinked(List<Strip> strips) {
    final present = strips.map((s) => s.ch).toSet();
    return strips.where((s) {
      final pair = _linkedPair(s.ch);
      return pair == null || pair.last != s.ch || !present.contains(pair.first);
    }).toList(growable: false);
  }

  /// Saved keys resolved to visible live strips in saved order. Unknown keys
  /// (desk reconfigured since the layout was saved) are ignored; duplicates
  /// collapse to first occurrence.
  List<Strip> _stripsForKeys(Iterable<String> keys) =>
      _collapseLinked(_resolveKeys(keys));

  List<Strip> _resolveKeys(Iterable<String> keys) {
    final byKey = {
      for (final s in store.engine.strips)
        if (s.key != 'main' &&
            (store.isMixerStripVisible(s) || !store.engine.hasConnector(s.ch)))
          s.key: s,
    };
    final picked = <Strip>[];
    for (final key in keys) {
      final strip = byKey[key];
      if (strip == null || picked.any((s) => s.key == key)) continue;
      picked.add(strip);
    }
    return picked;
  }

  /// Active custom layer for this mixer connection, or the built-in All
  /// layer. The selection is scoped to the connection, so changing mixers,
  /// reconnecting remotely or working offline never inherits another
  /// mixer's layer.
  MixerLayer get activeLayer {
    final selection = PrefsService.instance.mixerSelection(store.mixerScope);
    if (selection != null && selection.startsWith(_layerSelectionPrefix)) {
      final id = selection.substring(_layerSelectionPrefix.length);
      for (final layer in PrefsService.instance.mixerLayers) {
        if (layer.id == id) return layer;
      }
    }
    return MixerLayer.all();
  }

  bool get isCustomLayerActive => _spill == null && !activeLayer.isAll;

  static const _layerSelectionPrefix = 'layer:';

  /// Current top-level picker selection: an app layer (`layer:<id>`) or the
  /// live bank/view key (`view:all`, `custom:<id>`, `ch1`, `view:view1_assign`).
  String get selectionKey => isCustomLayerActive
      ? '$_layerSelectionPrefix${activeLayer.id}'
      : store.bank;

  /// Human label for the always-visible layers bar.
  String get selectionLabel {
    final layer = activeLayer;
    if (!layer.isAll) return layer.name;
    if (store.bank == 'view:all') return 'All';
    for (final bank in store.banks) {
      if (bank.key == store.bank) return bank.label;
    }
    return 'All';
  }

  /// Custom view currently shown as a bank, if any.
  CustomMixerView? get activeCustomView {
    if (!activeLayer.isAll || !store.bank.startsWith('custom:')) return null;
    final id = store.bank.substring('custom:'.length);
    return store.customMixerViews.where((view) => view.id == id).firstOrNull;
  }

  /// Layout editing is explicit and only mutates app-owned membership:
  /// a saved layer or a custom view. Native banks and All stay read-only.
  bool get canEditLayout => !activeLayer.isAll || activeCustomView != null;

  /// Raw saved key order, including keys the current desk cannot resolve.
  /// Keeping them means editing a layer on a reconfigured desk does not
  /// silently delete entries that may return later.
  List<String> get editableChannelKeys => !activeLayer.isAll
      ? [...activeLayer.channelKeys]
      : [...?activeCustomView?.stripKeys];

  /// Live channels available to add, filtered by the same surface/access
  /// rules the mixer uses. The master is never part of a layer or view.
  List<LayerChannelOption> get layerChannels => [
    for (final strip in store.engine.strips)
      if (strip.key != store.masterProcessingTarget &&
          strip.key != 'main' &&
          store.isMixerStripVisible(strip) &&
          store.accessTargetAllowed(strip.key))
        layerChannel(store.engine, strip),
  ];

  LayerChannelOption? channelOptionFor(String key) {
    for (final option in layerChannels) {
      if (option.key == key) return option;
    }
    for (final strip in store.engine.strips) {
      if (strip.key == key && !store.engine.hasConnector(strip.ch)) {
        return layerChannel(store.engine, strip);
      }
    }
    return null;
  }

  // A saved pin may become the secondary half of a stereo strip.
  // Keep one visible strip and retain the provider's access restrictions.
  List<MixerChannel> pinnedChannels(List<String> keys) {
    final strips = store.engine.strips;
    final resolved = <String>{};
    for (final key in keys) {
      final strip = strips.where((s) => s.key == key).firstOrNull;
      if (strip == null || !store.accessTargetAllowed(key)) continue;
      final pair = _linkedPair(strip.ch);
      final primary = pair == null
          ? strip
          : strips.where((s) => s.ch == pair.first).firstOrNull;
      if (primary == null ||
          primary.key == store.masterProcessingTarget ||
          !store.accessTargetAllowed(primary.key)) {
        continue;
      }
      resolved.add(primary.key);
    }
    return channelsForKeys(resolved);
  }

  /// Resolve saved keys to live mixer strips in saved order. Used by the
  /// in-place layout editor so a draft can render before anything is saved.
  List<MixerChannel> channelsForKeys(Iterable<String> keys) =>
      _stripsForKeys(keys).map(_channel).toList();

  /// Re-merge a visible order with the raw saved order so keys the current
  /// desk cannot resolve keep their place during reordering.
  List<String> mergeVisibleOrder(
    List<String> saved,
    List<String> visibleOrder,
  ) {
    final visible = visibleOrder.toSet();
    final merged = <String>[];
    var next = 0;
    for (final key in saved) {
      if (!visible.contains(key)) {
        merged.add(key);
      } else if (next < visibleOrder.length) {
        merged.add(visibleOrder[next++]);
      }
    }
    while (next < visibleOrder.length) {
      merged.add(visibleOrder[next++]);
    }
    return merged;
  }

  /// Custom layers ignore the bank rail: their channel source is the layer's
  /// own [MixerLayer.channelKeys] order, not the bank-filtered surface
  /// strips. The All layer keeps today's bank paging behavior unchanged.
  List<Strip> get _viewMembers {
    final entry = _spill;
    if (entry != null) {
      final byKey = {for (final strip in store.engine.strips) strip.key: strip};
      final members = entry.menu
          .levelKeys(entry.group.strips)
          .expand(entry.menu.levelScope)
          .map((key) => byKey[key])
          .toList();
      return members.contains(null) ? const [] : members.cast<Strip>();
    }
    final layer = activeLayer;
    if (layer.isAll) {
      return store.strips.where((s) => s.key != 'main').toList(growable: false);
    }
    return _resolveKeys(layer.channelKeys);
  }

  /// Custom layers page by their own density; All keeps the configured size.
  int get effectivePageSize {
    final entry = _spill;
    if (entry != null) return entry.menu.levelKeys(entry.group.strips).length;
    return isCustomLayerActive ? activeLayer.effectiveStripsPerPage : _pageSize;
  }

  int get pageCount => (_effectiveStrips.length / effectivePageSize).ceil();
  int get muteGroupCount => store.engine.muteGroupCount;
  String muteGroupLabel(int group) => store.engine.muteGroupLabel(group);
  bool get hasSolo => store.hasSolo;

  /// Per-strip control notifiers (passthrough to the store): strips listen
  /// to their own ch so fader/mute/pan writes rebuild one strip, never the
  /// page. See AppStore: the hot path updates these in place with no
  /// global notifyListeners().
  ValueListenable<double> faderNoteOf(int? ch, bool master) =>
      master || ch == null ? store.masterFaderNote : store.mixerFaderOf(ch);
  ValueListenable<bool> muteNoteOf(int? ch, bool master) =>
      master || ch == null ? store.masterMutedNote : store.muteOf(ch);
  ValueListenable<double> panNoteOf(int ch) => store.panNoteOf(ch);
  ValueListenable<bool> soloNoteOf(int ch) => store.soloNoteOf(ch);
  List<MixerChannel> get channels =>
      _pageStrips.map(_channel).toList(growable: false);

  /// Personal monitors follow the complete routable roster independently
  /// of the engineer's bank, layer or page. No master is part of this list.
  List<Strip> get _monitorSources {
    if (sendsOnFadersBusName == null) return const [];
    final strips = store.assignmentStrips
        .where(store.isMixerStripVisible)
        .where((s) => store.accessTargetAllowed(s.key))
        .toList();
    final ids = strips.map((s) => s.ch).toSet();
    return strips.where((s) {
      final pair = _linkedPair(s.ch);
      return pair == null || (pair.first == s.ch && ids.contains(pair.last));
    }).toList();
  }

  List<MixerChannel> get personalChannels {
    final visible = _monitorSources;
    final key =
        _monitorKey == 'master' || visible.any((s) => s.key == _monitorKey)
        ? _monitorKey
        : visible.firstOrNull?.key;
    return [
      for (final s in visible)
        _channel(s, selected: s.key == key, monitor: true),
    ];
  }

  /// Empty-state copy for an app layer or custom view with no resolvable
  /// channels.
  String get layerEmptyMessage {
    final view = activeCustomView;
    if (view != null) return '“${view.name}” has no channels to show.';
    return '“${activeLayer.name}” has no channels to show.';
  }

  String _stripNumber(Strip strip) {
    final pair = _linkedPair(strip.ch);
    if (pair != null && pair.length == 2) {
      final rows = {for (final s in store.engine.strips) s.ch: s};
      final a = rows[pair.first], b = rows[pair.last];
      if (a != null && b != null) {
        return '${_singleNumber(a)}–${_singleNumber(b)}';
      }
    }
    return _singleNumber(strip);
  }

  String _singleNumber(Strip strip) {
    final family = store.engine.topology.where((row) {
      final first = (row['first'] as num).toInt();
      final count = (row['count'] as num).toInt();
      return strip.ch >= first && strip.ch < first + count;
    }).firstOrNull;
    if (family == null) return '${strip.ch + 1}';
    final index = strip.ch - (family['first'] as num).toInt() + 1;
    if (family['kind'] == 'in') return '$index';
    return switch (family['key']) {
      'aux' => 'AUX',
      'fxret' => 'FX $index',
      'fxsnd' => 'FX $index',
      'bus' => 'BUS $index',
      'dca' => 'DCA $index',
      _ => '${family['label'] ?? 'Strip'} $index',
    };
  }

  MixerChannel _channel(
    Strip s, {
    bool? selected,
    bool monitor = false,
    double? levelOverride,
    String? nameOverride,
  }) => MixerChannel(
    key: s.key,
    name:
        nameOverride ??
        (s.name.isEmpty ? s.key.replaceAll('/', '').toUpperCase() : s.name),
    number: _stripNumber(s),
    channel: s.ch,
    artwork: demo ? s.ch.clamp(0, 7) : -1,
    colorChoice: store.channelColorChoice(s.ch),
    icon: _icon(s.ch),
    fader: levelOverride ?? store.mixerFaderOf(s.ch).value,
    pan: store.panOf(s.ch),
    muted: store.muteOf(s.ch).value,
    solo: store.soloOf(s.ch),
    selected: selected ?? _selectedKey == s.key,
    master: false,
    meter: store.meterOf(s.ch),
    reduction: store.reductionOf(s.ch),
    eqStrip: monitor ? null : s.ch,
    params: monitor
        ? const {}
        : Map.unmodifiable({
            ...?store.engine.params[s.ch],
            // Gain edits are optimistic; engine snapshots lag behind the drag.
            if (store.channelIndex == s.ch && store.paramNum('gain') != null)
              'gain': store.paramNum('gain')!,
            if (store.engine.grGate.containsKey(s.ch))
              'gate_gr': store.engine.grGate[s.ch]!,
            if (store.engine.grComp.containsKey(s.ch))
              'comp_gr': store.engine.grComp[s.ch]!,
          }),
    unavailable: store.engine.hasConnector(s.ch) ? null : noInputReason,
  );
  ResolvedChannelIcon _icon(int channel) {
    final target = store.captureNameTarget(channel);
    return target == null
        ? const ResolvedChannelIcon(ChannelIconSelection.followProvider())
        : store.resolveChannelIcon(target);
  }

  Strip? get _masterStrip => store.engine.strips
      .where((s) => s.key == store.masterProcessingTarget)
      .firstOrNull;

  int? get masterIdentityChannel => _masterStrip?.ch;

  MixerChannel get master => masterFor(personalMix: false);

  MixerChannel masterFor({required bool personalMix}) {
    final target = store.masterProcessingTarget;
    final strip = _masterStrip;
    final bus = target.startsWith('bus/');
    final busNumber = bus ? int.tryParse(target.substring(4)) : null;
    final mainNumber = target.startsWith('main/')
        ? int.tryParse(target.substring(5))
        : null;
    return MixerChannel(
      key: 'master',
      name: store.masterName == 'MAIN' ? 'Main' : store.masterName,
      number: target == 'main'
          ? 'LR'
          : (busNumber ?? mainNumber)?.toString() ?? store.masterName,
      channel: null,
      artwork: 8,
      icon: strip == null
          ? const ResolvedChannelIcon(ChannelIconSelection.followProvider())
          : _icon(strip.ch),
      colorChoice: strip != null ? store.channelColorChoice(strip.ch) : null,
      fader: store.masterFader,
      pan: 0,
      muted: store.masterMuted,
      solo: store.soloOf(-1),
      selected: (personalMix ? _monitorKey : _selectedKey) == 'master',
      master: true,
      meter: store.masterMeter,
      reduction: strip == null ? null : store.reductionOf(strip.ch),
      eqStrip: strip?.ch,
      params: strip == null
          ? const {}
          : Map.unmodifiable(store.engine.params[strip.ch] ?? const {}),
    );
  }

  MixerChannel? get selected {
    if (_selectedKey == 'master') return master;
    for (final s in store.engine.strips) {
      if (s.key == _selectedKey) return _channel(s);
    }
    return channels.where((c) => c.unavailable == null).firstOrNull;
  }

  /// Processing follows the store's open channel, including direct navigation.
  /// Highlight its real strip without changing mixer selection or bank/scroll.
  MixerChannel? get selectedProcessing {
    if (store.outputProcessingTarget != null) return master;
    for (final strip in store.engine.strips) {
      if (strip.ch == store.channelIndex) {
        return strip.key == store.masterProcessingTarget
            ? master
            : _channel(strip, selected: true);
      }
    }
    return null;
  }

  Object? _soloSession;
  Map<({String key, String? peer, int? generation}), bool?> _previousSoloBank =
      const {};
  int _followRevision = 0;
  int get followRevision => _followRevision;
  bool _gridAttached = false;

  // A custom musician view and processing pages have no strip list to
  // follow. Treat each return to that list as a fresh observation.
  void stripGridAttached(bool attached) {
    if (_disposed || _gridAttached == attached) return;
    _gridAttached = attached;
    _followSolo(reset: true);
  }

  void _followSolo({bool reset = false}) {
    final engine = store.engine;
    if (!_gridAttached ||
        !PrefsService.instance.followLastSolo ||
        !engine.connected ||
        !engine.capsReady ||
        !store.accessFamilyAllowed(AccessFamily.channelSolo)) {
      _soloSession = null;
      _previousSoloBank = const {};
      return;
    }
    final session = (
      engine.driver,
      engine.session,
      engine.syncEpoch,
      store.controlAccessEpoch,
    );
    final previous = _previousSoloBank;
    final canFollow = !reset && _soloSession == session;
    _soloSession = session;
    final current = _previousSoloBank = store.observedSoloBank;
    if (!canFollow) return;
    // For a verified pair the two notifications can arrive in different
    // frames. Carry only one partial transition, never an ambiguous batch.
    final rising = current.keys.where(
        (key) => current[key] == true && previous[key] != true);
    if (current.containsValue(null)) {
      final split = current.keys.where((key) => current[key] == null).singleOrNull;
      if (split != null && rising.isEmpty) current[split] = previous[split];
      return;
    }
    final target = rising.singleOrNull;
    if (target == null || previous[target] != false) return;
    final keys = {target.key, ?target.peer};
    if (!keys.every(store.accessTargetAllowed)) return;
    // Stay on the selected or displayed side of a folded pair. If a
    // custom layer contains only one side, never reveal the hidden one.
    // Follow may intentionally move to a different page.
    final members = target.peer == null ? _viewMembers : _effectiveStrips;
    final visible = members.where((s) => keys.contains(s.key));
    final next = visible.where((s) => s.key == _selectedKey).firstOrNull ??
        visible.firstOrNull;
    if (next == null) return;
    final index = _memberPageIndex(next);
    if (index < 0) return;
    _rememberMember(next.ch);
    _page = index ~/ effectivePageSize;
    _selectedKey = next.key;
    readoutFocus.value = (key: next.key, control: MixerReadoutControl.volume);
    _followRevision++;
  }

  void _changed() {
    if (_disposed) return;
    final session = (store.engine.driver, store.connectionEpoch);
    if (_memberSession != session) {
      _memberSession = session;
      _secondMembers.clear();
      _spillSeconds.clear();
    }
    _checkSpill();
    if (_driver != store.engine.driver) {
      _driver = store.engine.driver;
      _selectedKey = null;
      _monitorKey = null;
      readoutFocus.value = _noFocus;
      _page = 0;
      _restoredSelectionToken = null;
    }
    _maybeRestoreSelection();
    _sanitizeSelection();
    _followSolo();
    _alignPageSelection();
    notifyListeners();
  }

  /// Restore the saved layer/view for this exact mixer connection once the
  /// provider has advertised its capabilities. Nothing is written to the
  /// mixer: only the UI selection and local prefs change.
  void _maybeRestoreSelection() {
    if (_disposed || _restoringSelection) return;
    final engine = store.engine;
    final ready = engine.driver == 'sim'
        ? engine.connected && engine.strips.isNotEmpty
        : engine.connected && engine.capsReady && store.banks.isNotEmpty;
    if (!ready) return;
    final scope = store.mixerScope;
    final token = '${engine.session}:$scope';
    if (_restoredSelectionToken == token) return;
    _restoredSelectionToken = token;
    unawaited(_restoreSelection(scope));
  }

  String? _restoredScope;

  Future<void> _restoreSelection(String scope) async {
    if (_disposed) return;
    _restoringSelection = true;
    try {
      final prefs = PrefsService.instance;
      final banks = store.banks;
      bool hasBank(String key) => banks.any((bank) => bank.key == key);
      final saved = prefs.mixerSelection(scope);
      String? key = saved;
      if (key != null && key.startsWith(_layerSelectionPrefix)) {
        final id = key.substring(_layerSelectionPrefix.length);
        if (!prefs.mixerLayers.any((layer) => layer.id == id)) {
          key = hasBank('view:all') ? 'view:all' : null;
        }
      } else if (key == null || !hasBank(key)) {
        key = hasBank('view:all') ? 'view:all' : banks.firstOrNull?.key;
      }
      if (key == null || _disposed) return;
      if (!key.startsWith(_layerSelectionPrefix) && store.bank != key) {
        store.setBank(key);
      } else if (key.startsWith(_layerSelectionPrefix) &&
          !hasBank(store.bank)) {
        // Keep the previous native bank alongside a layer when it is valid
        // for this mixer; otherwise start on All if the provider has it.
        final fallback = hasBank('view:all') ? 'view:all' : banks.first.key;
        store.setBank(fallback);
      }
      if (prefs.mixerSelection(scope) != key) {
        await prefs.setMixerSelection(scope, key);
      }
      if (_disposed) return;
      // The same mixer came back: stay on the strip the operator was using.
      final returned = _restoredScope == scope;
      _restoredScope = scope;
      if (returned) {
        _alignPageSelection();
        notifyListeners();
        return;
      }
      _page = 0;
      // Restore selection is UI-only. Do not open/focus a channel: opening a
      // strip can send a focus command to the desk, and a saved view must not
      // write mixer state or routing when it is restored.
      _selectedKey = channels.firstOrNull?.key;
      notifyListeners();
    } catch (error) {
      // A failed local write must not break the connection; keep the current
      // valid fallback and surface it only in debug logs.
      debugPrint('Could not restore mixer selection: $error');
    } finally {
      _restoringSelection = false;
    }
  }

  /// A saved view can disappear or a desk can stop advertising a bank while
  /// the app is running. Fall back to All instead of rendering another
  /// mixer's selection or an invalid bank.
  void _sanitizeSelection() {
    if (_disposed || _restoringSelection || _sanitizingSelection) return;
    final banks = store.banks;
    if (banks.isEmpty) return;
    final key = PrefsService.instance.mixerSelection(store.mixerScope);
    if (key != null && key.startsWith(_layerSelectionPrefix)) {
      final id = key.substring(_layerSelectionPrefix.length);
      if (PrefsService.instance.mixerLayers.any((layer) => layer.id == id)) {
        return;
      }
    } else if (key != null && banks.any((bank) => bank.key == key)) {
      return;
    }
    if (store.bank != 'view:all' &&
        (key != null || !banks.any((bank) => bank.key == store.bank))) {
      _sanitizingSelection = true;
      store.setBank('view:all');
      _sanitizingSelection = false;
    }
    if (key != null) {
      unawaited(_rememberSelection('view:all'));
    }
  }

  Future<void> _rememberSelection(String key) async {
    final prefs = PrefsService.instance;
    if (prefs.mixerSelection(store.mixerScope) == key) return;
    await prefs.setMixerSelection(store.mixerScope, key);
  }

  /// Layer prefs changed (possibly from Settings while the mixer is open):
  /// clamp the page to the new source and drop a selection the layer cannot
  /// resolve. Prefs notifies on every preference write, so this stays cheap
  /// and never writes prefs back (no notify loop).
  void _layersChanged() {
    if (_disposed) return;
    _sanitizeSelection();
    _followSolo(reset: true);
    _checkSpill();
    _alignPageSelection();
    notifyListeners();
  }

  void configurePageSize(int count) {
    if (_pageSize == count) return;
    final first = _page * _pageSize;
    _pageSize = count;
    if (isCustomLayerActive || _spill != null) return;
    _page = first ~/ count;
    _alignPageSelection();
    notifyListeners();
  }

  bool get canOpenMasterProcessing => store.outputProcessingControls.any(
    (control) =>
        control.target == store.masterProcessingTarget &&
        store.destinationControlIsCurrent(control),
  );

  String get masterProcessingUnavailableReason {
    if (!store.accessFamilyAllowed(AccessFamily.masterDsp) ||
        !store.accessTargetAllowed(store.masterProcessingTarget)) {
      return 'Output processing is limited on this device.';
    }
    return 'This connection does not provide processing controls for ${store.masterName}.';
  }

  String? outputSurfaceFor(ChannelTab tab) {
    final surfaces = store.outputProcessingControls
        .where((c) => c.target == store.masterProcessingTarget)
        .map((c) => c.surface);
    return switch (tab) {
      ChannelTab.eq => surfaces.contains('output_peq') ? 'output_peq' : 'output_geq',
      ChannelTab.comp => 'output_comp',
      ChannelTab.input => 'output_controls',
      ChannelTab.gate => null,
    };
  }

  bool hasProcessor(MixerChannel channel, ChannelTab tab) {
    if (channel.master && canOpenMasterProcessing) {
      final surface = outputSurfaceFor(tab);
      return store.outputProcessingControls.any((c) =>
          c.target == store.masterProcessingTarget && c.surface == surface);
    }
    final index = channel.master ? masterIdentityChannel : channel.channel;
    return index != null && store.stripHasProcessor(index, tab);
  }

  bool openMasterProcessing(ChannelTab tab) {
    final target = store.masterProcessingTarget;
    if (!store.accessFamilyAllowed(AccessFamily.masterDsp) ||
        !store.accessTargetAllowed(target)) {
      return false;
    }
    if (canOpenMasterProcessing) {
      store.setTab(tab);
      store.openOutputProcessing(target);
      return store.outputProcessingTarget == target;
    }
    if (!mixerProviderPolicy(store.engine.driver).masterChannelProcessing) {
      return false;
    }
    final strip = store.engine.strips.where((s) => s.key == target).firstOrNull;
    if (strip == null || !store.hasStripEq(strip.ch)) return false;
    store.openChannel(strip.ch);
    store.setTab(tab);
    return true;
  }

  void selectMonitorSource(MixerChannel channel) {
    if (sendsOnFadersBusName == null) return;
    if (_monitorKey == channel.key) return;
    _monitorKey = channel.key;
    notifyListeners();
  }

  void select(MixerChannel channel) {
    final selectionChanged = _selectedKey != channel.key;
    if (selectionChanged && channel.channel != null) {
      _rememberMember(channel.channel!);
    }
    _selectedKey = channel.key;
    focusReadout(channel, MixerReadoutControl.volume);
    // A driver change or direct navigation can leave the open channel behind
    // the mixer selection. openChannel is a no-op when already aligned.
    if (channel.channel != null) store.openChannel(channel.channel!);
    if (selectionChanged) notifyListeners();
  }

  void selectFader(MixerChannel channel) {
    if (PrefsService.instance.selectOnFaderTouch) {
      select(channel);
    } else {
      focusReadout(channel, MixerReadoutControl.volume);
    }
  }

  // A second pointer can change mixes before Flutter retires the old
  // recognizer. Also reject a switch away and back between frames.
  Object get stripLayer => (_memberScope, store.mixerLayerRevision, _page);
  bool onStripLayer(Object layer) => !_disposed && stripLayer == layer;

  Object? faderScope(MixerChannel ch) {
    if (ch.unavailable != null) return null;
    final identity = store.mixerFaderIdentity(ch.master ? null : ch.channel);
    return identity == null ? null : (stripLayer, ch.key, ch.channel, identity);
  }

  bool _faderCurrent(MixerChannel ch, Object? scope) =>
      !_disposed &&
      scope != null &&
      scope == faderScope(ch) &&
      (ch.master
          ? store.masterControlKnown('fader')
          : ch.channel != null && store.canEditMixerFader(ch.channel!));

  /// A cap selects on pointer-down. Two fingers must not alternate global
  /// selection on every movement event, so drags pass [selectChannel] false.
  void setPosition(
    MixerChannel ch,
    double position, {
    required Object? scope,
    bool selectChannel = true,
  }) {
    bool current() => _faderCurrent(ch, scope);
    if (!position.isFinite || !current()) return;
    _setLevel(
      ch,
      MixerFaderScale.toEngine(position),
      guard: current,
      reviewedMotion: true,
      selectChannel: selectChannel,
    );
  }

  FineFaderMove? beginFineFader(
      MixerChannel ch, Object scope, double initial) {
    final channel = ch.master ? null : ch.channel;
    final note = faderNoteOf(channel, ch.master);
    bool current() => _faderCurrent(ch, scope);
    if (!initial.isFinite || note.value != initial || !current()) return null;
    // Stay in the existing UI level coordinate. Several finite low values
    // share the bottom painted position and cannot be recovered from it.
    var accumulated = initial;
    var visible = initial;
    // Keep the finger's sub-step travel while our own replies catch up.
    // A move outside this short history expires the drag instead of jumping
    // the remote fader back to an old position.
    final positions = <double>[initial];
    return (displacement, {nudge}) {
      if (!current() || !note.value.isFinite) return null;
      if (note.value != visible) {
        if (!positions.any((value) => (value - note.value).abs() < .000001)) {
          return null;
        }
        visible = note.value;
      }
      if (displacement == 0) return visible;
      accumulated = faderFromDrag(accumulated, displacement, 1, true);
      // At silence a single small keyboard nudge can still land within
      // the display law's floor. Advance to a representable position.
      if (nudge == true && !posToDb(accumulated).isFinite) {
        accumulated = faderFromDrag(accumulated, displacement, 1, true);
      }
      final target = store.fineFaderTarget(channel, accumulated, nudge: nudge);
      if (target == null) return null;
      // An upward drag at the lower limit must never silence a finite source.
      if (target.value == 0 && displacement > 0) return visible;
      if ((target.value - positions.last).abs() < .000001) return visible;
      _setLevel(ch, target.value,
          enteredDb: target.db, guard: current, reviewedMotion: true);
      positions.add(target.value);
      if (positions.length > 32) positions.removeAt(0);
      return visible = note.value;
    };
  }

  void nudgeFineSelected(bool increase) {
    final ch = selected;
    if (ch == null) return;
    final scope = faderScope(ch);
    if (scope == null) return;
    final initial = faderNoteOf(ch.channel, ch.master).value;
    beginFineFader(ch, scope, initial)
        ?.call(increase ? .01 : -.01, nudge: increase);
  }

  // Typed dB entries can reach below the last painted mark. Do not turn
  // those finite values into a bottom-of-travel gesture.
  void setLevelDb(MixerChannel ch, double db) {
    if (!db.isFinite && db != double.negativeInfinity) return;
    final scope = faderScope(ch);
    bool current() => _faderCurrent(ch, scope);
    if (!current()) return;
    final position = store.mixerEntryPosition(ch.master ? null : ch.channel, db);
    if (position == null) return;
    _setLevel(ch, position,
        enteredDb: db, guard: current, reviewedMotion: true);
  }

  void _setLevel(
    MixerChannel ch,
    double value, {
    double? enteredDb,
    bool Function()? guard,
    bool reviewedMotion = false,
    bool selectChannel = true,
  }) {
    if (selectChannel) selectFader(ch);
    if (ch.master) {
      store.setMasterFader(value, guard: guard);
    } else {
      final channel = ch.channel!;
      final scope = store.mixerFaderScope(channel);
      if (scope == null || !store.canEditMixerFader(channel)) return;
      if (!scope.native && store.sendsOnFaders &&
          !scope.members.every(store.canEditMixerFader)) {
        return;
      }
      void apply(int index) {
        if (enteredDb != null && store.sendsOnFaders) {
          store.setMixerSendDb(index, enteredDb,
              guard: guard, reviewedMotion: reviewedMotion);
        } else {
          store.setMixerFader(index, value,
              guard: guard, reviewedMotion: reviewedMotion);
        }
      }
      apply(channel);
      // Client-managed pairs still require one command per channel.
      if (!scope.native) {
        for (final mate in scope.members) {
          if (mate != channel) apply(mate);
        }
      }
    }
  }

  /// Capture gesture authority before a pointer sample waits for paint. A
  /// reconnect, destination switch or relationship/link change ends this edit;
  /// store writes still validate current capabilities and device access.
  ValueChanged<double> beginPositionEdit(MixerChannel ch) {
    final scope = faderScope(ch);
    final engine = store.engine;
    final session = engine.session;
    final destination = store.mixerFaderDestination;
    final access = store.controlAccessEpoch;
    final relationships = engine.outputRelationships;
    final pair = ch.channel == null ? null : _linkedPair(ch.channel!);
    return (position) {
      if (store.engine.session != session ||
          store.mixerFaderDestination != destination ||
          store.controlAccessEpoch != access ||
          (!ch.master &&
              !store.engine.strips.any(
                (s) => s.ch == ch.channel && s.key == ch.key,
              )) ||
          !listEquals(store.engine.outputRelationships, relationships) ||
          (ch.channel != null && !listEquals(_linkedPair(ch.channel!), pair))) {
        return;
      }
      setPosition(ch, position, scope: scope, selectChannel: false);
    };
  }

  bool canUnity(MixerChannel ch) {
    final channel = ch.master ? null : ch.channel;
    if (ch.master
        ? !store.masterControlKnown('fader')
        : channel == null ||
            !(_linkedPair(channel) ?? [channel]).every(store.canEditMixerFader)) {
      return false;
    }
    final range = store.mixerEntryRange(channel);
    if (range == null) return false;
    final live = ch.master
        ? store.masterFaderNote.value
        : ch.channel != null
        ? store.mixerFaderOf(ch.channel!).value
        : double.nan;
    final muted = ch.master
        ? store.masterMutedNote.value
        : ch.channel != null
        ? store.muteOf(ch.channel!).value
        : true;
    if (!live.isFinite) return false;
    return canResetLevelToUnity(posToDb(live),
        muted: muted, min: range.first, max: range.last);
  }

  void unity(MixerChannel ch, {required Object? scope}) {
    if (!_faderCurrent(ch, scope) || !canUnity(ch)) return;
    setPosition(ch, MixerFaderScale.positionForDb(0), scope: scope);
  }

  void toggleMute(MixerChannel ch, {bool Function()? guard}) {
    if (ch.master) {
      store.setMasterMuted(!store.masterMutedNote.value);
    } else {
      // Read the live notifier, not the snapshot: the page no longer
      // rebuilds on mute taps so ch.muted may be stale.
      final live =
          ch.channel != null ? store.muteOf(ch.channel!).value : ch.muted;
      store.setMute(ch.channel!, !live, guard: guard);
    }
  }

  void toggleSolo(MixerChannel ch) {
    store.toggleSolo(ch.master ? -1 : ch.channel!);
  }

  MixerPanDrag? beginPan(MixerChannel ch) {
    if (ch.master || ch.channel == null) return null;
    focusReadout(ch, MixerReadoutControl.pan);
    return store.beginMixerPan(ch.channel!);
  }

  void setPan(MixerChannel ch, double value) {
    if (ch.master) return;
    focusReadout(ch, MixerReadoutControl.pan);
    store.setPan(ch.channel!, value);
  }

  List<MixerChannel> get gainStrips => [
    for (final strip in store.engine.strips)
      if (store.accessTargetAllowed(strip.key) &&
          store.engine.hasConnector(strip.ch) &&
          store.gainFaderApplies(strip.ch))
        _channel(strip),
  ];

  List<double>? gainRangeOf(MixerChannel ch) {
    final index = ch.channel;
    if (ch.master ||
        index == null ||
        !store.canEditControl(index, 'gain') ||
        !store.engine.capsReady ||
        !store.engine.supportedParams.contains('gain') ||
        (!mixerProviderPolicy(store.engine.driver).offlineValues &&
            (!store.engine.connected ||
                !store.engine.valueKnown(index, 'gain')))) {
      return null;
    }
    final scope = store.preampScopeFor(index);
    final metadata = store.gainPresentationFor(index);
    if (metadata == null) return null;
    if (scope != null &&
        (!scope.editable || scope.gainMatch.isNotEmpty ||
            scope.gain == null || scope.gain != ch.params['gain'])) {
      return null;
    }
    return mixerProviderPolicy(store.engine.driver).requiresRoutedPreamp
        ? store.preampGainRangeFor(index)
        : parameterRange(metadata);
  }

  Object? gainContextOf(MixerChannel ch) {
    if (ch.master || ch.channel == null) return null;
    final scope = store.preampScopeFor(ch.channel!);
    return scope == null ? null : (scope.context, scope.gain, ch.key);
  }

  ParameterStep? gainStepOf(MixerChannel ch) {
    final range = gainRangeOf(ch);
    if (range == null) return null;
    return parameterStep({
      ...?store.gainPresentationFor(ch.channel!),
      'min': range.first,
      'max': range.last,
    });
  }

  bool hasPhantomOf(MixerChannel ch) =>
      ch.channel != null &&
      !ch.master &&
      store.canEditControl(ch.channel!, 'phantom') &&
      (!mixerProviderPolicy(store.engine.driver).requiresRoutedPreamp ||
          store.preampPhantomAvailableFor(ch.channel!) == true);

  final _preampReadings = <String, PreampReading>{};
  Object? _preampSession;

  /// What a strip shows for its preamp. While the mixer is read again after a
  /// source change this is the last reading, marked as [PreampReading.waiting].
  PreampReading? preampReadingOf(MixerChannel ch, {required bool phantom}) {
    final index = ch.channel;
    final gain = ch.params['gain'];
    final range = gainRangeOf(ch);
    final live = (
      range: gain is num && gain.isFinite ? range : null,
      gain: gain is num && gain.isFinite && range != null ? gain : null,
      phantom: phantom && hasPhantomOf(ch)
          ? switch (ch.params['phantom']) {
              true || 1 => true,
              false || 0 => false,
              _ => null,
            }
          : null,
      waiting: false,
    );
    if (index == null || ch.master) return live;
    final session = (store.engine.session, store.engine.syncEpoch);
    if (_preampSession != session) {
      _preampReadings.clear();
      _preampSession = session;
    }
    final last = _preampReadings[ch.key];
    if (last != null && store.preampReading(index)) {
      return (
        range: last.range,
        gain: last.gain,
        phantom: phantom ? last.phantom : null,
        waiting: true,
      );
    }
    return _preampReadings[ch.key] = live;
  }

  void setGain(MixerChannel ch, double value, {Object? expected}) {
    final range = gainRangeOf(ch);
    if (range == null ||
        !value.isFinite ||
        gainContextOf(ch) != expected) {
      return;
    }
    final step = gainStepOf(ch);
    if (store.gainPresentationFor(ch.channel!)?['step'] != null && step == null) {
      return;
    }
    focusReadout(ch, MixerReadoutControl.gain);
    store.openChannel(ch.channel!);
    if (store.stripKey != ch.key || gainContextOf(ch) != expected) return;
    store.cmdParam('gain', step?.snap(value) ?? value.clamp(range.first, range.last));
  }

  void nextPage(int delta) {
    final next = (_page + delta).clamp(0, (pageCount - 1).clamp(0, 999));
    if (next == _page) return;
    _page = next;
    _alignPageSelection();
    notifyListeners();
  }

  Future<void> setBank(String key) async {
    endSpill();
    if (!store.banks.any((bank) => bank.key == key)) return;
    if (store.bank == key && !isCustomLayerActive) {
      await _rememberSelection(key);
      return;
    }
    _page = 0;
    await _rememberSelection(key);
    store.setBank(key);
    _selectFirst();
  }

  void _selectFirst() {
    final first = channels.firstOrNull;
    if (first != null) select(first);
    notifyListeners();
  }

  /// Switch the active layer. Unknown ids are ignored (the All fallback in
  /// [activeLayer] would otherwise silently change the view). The selection is
  /// saved for this mixer connection only. Choosing All opens the All bank.
  Future<void> setActiveLayer(String id) async {
    endSpill();
    final prefs = PrefsService.instance;
    final known =
        id == MixerLayer.allLayerId ||
        prefs.mixerLayers.any((layer) => layer.id == id);
    if (!known) return;
    final key = id == MixerLayer.allLayerId
        ? 'view:all'
        : '$_layerSelectionPrefix$id';
    if (selectionKey == key) return;
    _page = 0;
    await _rememberSelection(key);
    if (id == MixerLayer.allLayerId &&
        store.banks.any((bank) => bank.key == 'view:all')) {
      store.setBank('view:all');
    }
    _selectFirst();
  }

  /// Replace the ordered membership of the app layer or custom view that is
  /// currently in Edit layout mode. Never touches mixer state or routing.
  Future<void> saveEditableChannelKeys(List<String> keys) async {
    final clean = <String>[];
    final seen = <String>{};
    for (final key in keys) {
      if (key.isNotEmpty && seen.add(key)) clean.add(key);
    }
    final view = activeCustomView;
    if (view != null) {
      await _saveEditableView(
        CustomMixerView(
          id: view.id,
          name: view.name,
          stripKeys: List.unmodifiable(clean),
        ),
      );
      return;
    }
    final layer = activeLayer;
    if (layer.isAll) return;
    await _saveEditableLayer(
      layer.copyWith(channelKeys: List.unmodifiable(clean)),
    );
  }

  Future<void> _saveEditableLayer(MixerLayer layer) async {
    final prefs = PrefsService.instance;
    final layers = [...prefs.mixerLayers];
    final index = layers.indexWhere((candidate) => candidate.id == layer.id);
    if (index < 0) return;
    layers[index] = layer;
    await prefs.setMixerLayers(layers);
  }

  Future<void> _saveEditableView(CustomMixerView view) async {
    final views = [
      for (final existing in store.customMixerViews)
        existing.id == view.id ? view : existing,
    ];
    await store.saveCustomMixerViews(views);
  }

  /// Channel-page swipes follow the complete bank/layer, across mixer pages,
  /// without jumping to the master or a different strip family.
  void moveProcessingSelection(int delta) {
    if (delta == 0 || store.outputProcessingTarget != null) return;
    final family = store.stripKey.split('/').first;
    final siblings = _processingMembers
        .where((s) => s.key.split('/').first == family).toList();
    final current = siblings.indexWhere((s) => s.key == store.stripKey);
    final next = current + delta.sign;
    if (current < 0 || next < 0 || next >= siblings.length) return;
    final target = siblings[next];
    final index = _memberPageIndex(target);
    if (index < 0) return;
    _page = index ~/ effectivePageSize;
    select(_channel(target));
  }

  void moveSelection(int delta) {
    final all = [...channels, master];
    final index = all.indexWhere((s) => s.key == _selectedKey);
    select(all[(index + delta).clamp(0, all.length - 1)]);
  }

  void nudgeSelected(double delta) {
    final ch = selected;
    if (ch != null) {
      // Live fader: snapshots go stale between global rebuilds now that
      // fader drags no longer notify.
      final live = ch.master
          ? store.masterFaderNote.value
          : ch.channel != null
          ? store.mixerFaderOf(ch.channel!).value
          : ch.fader;
      if (!live.isFinite) return;
      setPosition(
        ch,
        MixerFaderScale.fromEngine(live) + delta,
        scope: faderScope(ch),
      );
    }
  }

  /// Rail shortcut; groups that need a member review stay in the sheet.
  void toggleMuteGroup(int index) => store.muteGroup(index).toggle?.call();

  @override
  void dispose() {
    _disposed = true;
    midi.dispose();
    store.removeListener(_changed);
    PrefsService.instance.removeListener(_layersChanged);
    readoutFocus.dispose();
    faderTouchActive.dispose();
    super.dispose();
  }
}

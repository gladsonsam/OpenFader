import 'dart:async';
import 'dart:convert';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart' show WidgetsBinding;

import '../engine.dart';
import '../core/channel_name.dart';
import '../core/plain_error.dart';
import '../core/steps.dart';
import '../core/mixer_provider_policy.dart';
import '../core/monitor_group.dart';
import '../core/output_meters.dart' show MeterReduction;
import '../core/access_limits.dart';
import '../screens/channel.dart' show ChannelTab;
import '../core/channel_views.dart'
    show ParameterStep, ParameterStepValues, parameterRange, parameterStep;
import '../settings/prefs.dart';
import '../state/app_store.dart';
import '../u4law.dart';
import '../core/control_reset.dart';
import '../core/haptics.dart';
import 'custom_buttons.dart';
import 'design.dart';
import 'layout_file.dart';
import 'layout_match.dart';
import 'layout_setups.dart';
import 'mixer_layers.dart';
import 'mixer_setup.dart';
import 'store.dart' show MixerBusRole;
import 'strip_layout.dart';
import 'surface_layout.dart';
import 'page_fit.dart';
import 'page_layout.dart';
import 'pan_control.dart';

part 'button_levels.dart';
part 'channel_choice.dart';
part 'group_faders.dart';
part 'layout_edit.dart';
part 'layout_place.dart';
part 'midi_controls.dart';
part 'page_pieces.dart';
part 'linked_members.dart';

enum MixerDestination {
  meters,
  monitor,
  channel,
  scenes,
  fx,
  routing,
  names,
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

typedef _OwnStrips = ({
  Map<String, StripLayout> channels,
  Map<StripKind, StripLayout> room,
});
const _OwnStrips _noOwnStrips = (channels: {}, room: {});

typedef MixerReadoutFocus = ({String? key, MixerReadoutControl control});

/// The channels of one group on the faders, in place of the open page.
sealed class MixerSpill {
  const MixerSpill();
  String get id;
}

/// An own group.
class MonitorSpill extends MixerSpill {
  final MonitorGroupMenu menu;
  final MonitorGroup group;
  const MonitorSpill(this.menu, this.group);
  @override
  String get id => group.id;
}

/// The channels of a DCA, by the key of its strip.
class ControlGroupSpill extends MixerSpill {
  final String key;
  const ControlGroupSpill(this.key);
  @override
  String get id => key;
}

/// Immutable strip input shared by phone/tablet/desktop. Meter notifications
/// are independent of control snapshots and go straight to the meter painter.
class MixerChannel {
  final String key, name, number;

  /// Somebody gave it this name. Otherwise it says which strip it is.
  final bool named;

  /// What the mixer called this strip last time, until it sends the name.
  /// Only to look at, dimmed: [name] is what is known now.
  final String? rememberedName;
  final int? channel;

  /// Legacy simulation processing fixture index; never icon identity.
  final int artwork;
  final ChannelColorChoice? colorChoice;

  /// The color was not read yet, so none is shown.
  final bool colorPending;
  final ResolvedChannelIcon icon;
  final double fader, pan;
  final bool muted, solo, selected, master;
  final ValueListenable<double> meter;

  /// The mixer reports a level for this strip.
  final bool metered;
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
    this.named = true,
    this.rememberedName,
    required this.number,
    required this.channel,
    required this.artwork,
    this.colorChoice,
    this.colorPending = false,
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
    this.metered = true,
    this.reduction,
    required this.params,
    this.eqStrip,
    this.unavailable,
  });
  String get shownName => rememberedName ?? name;

  /// Number and name in one line, without saying the same twice.
  String get title => named && name.isNotEmpty && name != number
      ? '$number  $name'
      // Of a pair, the name only tells one of the two.
      : name.isEmpty || number.contains('–')
      ? number
      : name;
  String get levelLabel => '${fmtDb(fader)} dB';

  /// An empty place between strips.
  bool get spacer => isSpace(key);

  static final _signs = RegExp(r'[^a-z0-9]');
  static final _zeros = RegExp(r'([a-z])0+(?=\d)');

  /// False where the name says the same, as on "DCA 1" without a name.
  bool get showsNumber {
    String plain(String text) => text
        .toLowerCase()
        .replaceAll(_signs, '')
        .replaceAllMapped(_zeros, (m) => m[1]!);
    final label = plain(number);
    if (int.tryParse(label) != null) return true;
    if (!named && rememberedName == null) return false;
    final shown = plain(shownName);
    return shown != label && shown != plain(key);
  }

  bool get showsArtwork => icon.selection.kind != ChannelIconKind.none;
}

/// One controller for a session, retained by AppShell across page navigation.
/// It adapts AppStore; it does not own a second poll loop or engine state.
class MixerController extends ChangeNotifier {
  final AppStore store;
  late final MidiControls midi = MidiControls._(this);
  late final LayoutEdit edit = LayoutEdit._(this);
  late final ChannelChoice choice = ChannelChoice._(this);
  final _groupFaders = <(String, String), GroupFader>{};
  String? _selectedKey;
  String? _monitorKey;

  bool _isPinned(String key) =>
      surface.pins.contains(key) &&
      store.accessTargetAllowed(key) &&
      store.engine.strips.any(
        (s) => s.key == key && store.isMixerStripVisible(s),
      );

  MixerChannel? get monitorSelection {
    if (_monitorKey == 'master' && personalMaster) {
      return masterFor(personalMix: true);
    }
    final roster = _monitorSources;
    final source =
        roster.where((s) => s.key == _monitorKey).firstOrNull ??
        roster.firstOrNull;
    return source == null
        ? null
        : _monitorChannel(source, selected: true);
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

  final _touches = <int>{};

  /// Every finger on the mixer, whatever it is on.
  void touch(int pointer, bool down) =>
      down ? _touches.add(pointer) : _touches.remove(pointer);
  void clearTouches() => _touches.clear();
  bool get touched => faderTouchActive.value || _touches.isNotEmpty;
  bool touchedBeside(int? pointer) =>
      faderTouchActive.value || _touches.any((other) => other != pointer);

  /// Whether holding a part of the mixer opens the editor at it. A musician
  /// does not get it, nor anyone while the limits of this device are locked.
  bool get canHoldToEdit =>
      !edit.active && !choice.active && _spill == null && canEditLayout;
  bool get canEditLayout =>
      store.engine.strips.isNotEmpty &&
      store.engine.clientPolicy?.role != 'musician' &&
      !store.accessLocked;

  /// Readout focus is independent of strip selection. Focus changes rebuild
  /// only the toolbar; control writes retain their existing store behavior.
  late final readoutFocus = _ReadoutFocus(this);

  MixerChannel? get readoutChannel {
    final key = readoutFocus.value.key;
    if (key == 'master') return master;
    for (final strip in _effectiveStrips) {
      if (strip.key == key) return _channel(strip);
    }
    return selected;
  }

  void focusReadout(MixerChannel ch, MixerReadoutControl control) {
    readoutFocus.value = (key: ch.key, control: control);
  }

  /// Back to the selected strip. A musician's mix has a focus of its own.
  void focusSelected() => readoutFocus.value = _noFocus;

  static const MixerReadoutFocus _noFocus = (
    key: null,
    control: MixerReadoutControl.volume,
  );

  /// Restore is idempotent per connection session. The scoped selection is
  /// applied only after the provider advertises its banks/views, so a slow
  /// handshake cannot overwrite the saved choice with a premature fallback.
  String? _restoredSelectionToken;
  bool _restoringSelection = false;
  bool _sanitizingSelection = false;

  /// Horizontal scroll offset, retained across tab switches so returning
  /// home lands on the same mixer view.
  double scrollOffset = 0;

  /// What pages built from pieces have to fit, as the mixer page found it.
  PageFit? pageFit;
  ({PageLayout from, PageFit fit, PageLayout page})? _fitted;

  /// The same once the window has come to rest.
  void fitPages(PageFit fit) {
    if (_disposed || fit == pageFit) return;
    pageFit = fit;
    notifyListeners();
  }

  /// The screen each page built from pieces was left on.
  final pageScreens = <String, int>{};
  bool _disposed = false;
  String _driver;
  /// What a button can act on outside the strips.
  final ButtonTargets? buttonTargets;
  MixerController(this.store, {this.buttonTargets}) : _driver = store.engine.driver {
    _memberSession = (store.engine.driver, store.connectionEpoch);
    store.addListener(_changed);
    PrefsService.instance.addListener(_layersChanged);
    _maybeRestoreSelection();
  }
  bool get demo => store.engine.driver == 'sim';

  /// A show is open for a mixer that is not here.
  bool get prepared => store.engine.prepared;

  /// There is no name of a mixer to show as connected.
  bool get noMixer => store.engine.noMixer;
  bool get connected => store.engine.connected && !store.lastKnown;
  String get connectionDisplayName {
    final model = store.engine.shownModel.trim();
    // Use the identity reported by the provider. One protocol can serve
    // consoles from multiple manufacturers; the UI cannot infer a make.
    return model.isEmpty ? 'Mixer' : model;
  }

  String? get sendsOnFadersBusName =>
      store.sendsOnFaders ? store.masterName : null;

  /// An edit stays with its mixer while a new connection has not said which
  /// mixer it is.
  String get mixerScope =>
      (store.mixerIdentified ? null : edit._heldScope) ?? store.mixerScope;

  String get error => store.mixerBanner;
  List<int>? _linkedPair(int channel) {
    final members = store.mixerFaderScope(channel)?.members;
    return members != null && members.length > 1 ? members : null;
  }

  final _secondMembers = <(String, String)>{};
  final _spillSeconds = <(String, String)>{};
  late (String, int) _memberSession;

  MixerSpill? _spill;
  MixerSpill? get spill => _spill;

  /// The name of the group on the faders.
  String? get spillName => switch (_spill) {
    MonitorSpill(:final group) => group.name,
    ControlGroupSpill(:final key) =>
      switch (store.engine.strips
          .where((strip) => strip.key == key)
          .firstOrNull) {
        final strip? => store.engine.stripName(strip),
        null => plainKey(key),
      },
    null => null,
  };
  ({String? key, MixerReadoutFocus focus, String bank, String layer})?
  _beforeSpill;
  void _alignPageSelection() {
    // A lost connection empties the surface, and a new one first has to say
    // which mixer it is. Keep the operator's place until then.
    if (!_pagesReady) return;
    final visible = _effectiveStrips;
    bool present(String? key) =>
        key == 'master' ||
        (key != null && _isPinned(key)) ||
        visible.any((strip) => strip.key == key);
    if (!present(_selectedKey)) _selectedKey = visible.firstOrNull?.key;
    final focusKey = readoutFocus.value.key;
    if (focusKey != null && !present(focusKey)) {
      readoutFocus.value = (
        key: _selectedKey,
        control: MixerReadoutControl.volume,
      );
    }
  }

  /// Whether the channels of this strip, a DCA, can go on the faders.
  bool canSpill(MixerChannel ch) =>
      !ch.master &&
      !edit.active &&
      !choice.active &&
      _spillAvailable(ControlGroupSpill(ch.key));

  bool _spillAvailable(MixerSpill entry) => switch (entry) {
    MonitorSpill() => _monitorSpillAvailable(entry),
    ControlGroupSpill(:final key) =>
      store.accessTargetAllowed(key) &&
          store.controlGroupMembers(key)?.isNotEmpty == true,
  };

  bool _monitorSpillAvailable(MonitorSpill entry) {
    if (!store.monitorGroupsCurrent(entry.menu) ||
        !entry.menu.complete(entry.group.strips)) {
      return false;
    }
    try {
      return store.monitorGroups(entry.menu).any(entry.group.matches) &&
          entry.group.strips.every(
            (key) => store.monitorMemberAvailable(entry.menu, key),
          );
    } on MonitorGroupException {
      return false;
    }
  }

  /// A spill temporarily overrides the layer and bank without writing
  /// either preference. Never drop an unavailable member from the group.
  bool startSpill(MixerSpill entry) {
    if (!_spillAvailable(entry)) return false;
    _beforeSpill ??= (
      key: _selectedKey,
      focus: readoutFocus.value,
      bank: store.bank,
      layer: activeLayer.id,
    );
    _spill = entry;
    _spillSeconds.clear();
    _selectedKey = switch (entry) {
      MonitorSpill(:final menu, :final group) =>
        menu.levelScope(group.strips.first).first,
      ControlGroupSpill() => _effectiveStrips.first.key,
    };
    readoutFocus.value = (
      key: _selectedKey,
      control: MixerReadoutControl.volume,
    );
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
    if (!_pagesReady) {
      // The connection was lost. The strips from before come back with it.
      readoutFocus.value = previous.focus;
      return;
    }
    final keys = {'master', for (final s in _effectiveStrips) s.key};
    _selectedKey = keys.contains(previous.key)
        ? previous.key
        : channels.firstOrNull?.key;
    readoutFocus.value = keys.contains(previous.focus.key)
        ? previous.focus
        : (key: null, control: MixerReadoutControl.volume);
  }

  bool _gainOnFaders = false;
  String _gainMix = '';

  /// The gain under a finger, before the mixer is told.
  final gainInHand = ValueNotifier<({String key, String text})?>(null);

  /// Ends [gainInHand] without the finger, once the strips are built.
  void dropGainInHand() {
    final held = gainInHand.value;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!_disposed && gainInHand.value == held) gainInHand.value = null;
    });
  }

  /// Whether the faders of the strips set the input gains.
  bool get gainOnFaders => _gainOnFaders;

  /// Brings the mixer on screen, where another page can be open.
  VoidCallback? onShowMixer;

  void startGain() {
    if (_disposed ||
        _gainOnFaders ||
        edit.active ||
        !store.gainFadersAvailable) {
      return;
    }
    _gainOnFaders = true;
    _gainMix = store.mixerFaderDestination;
    store.setGainFadersActive(true);
    readoutFocus.value = readoutFocus.value;
    onShowMixer?.call();
    notifyListeners();
  }

  void endGain() {
    if (!_gainOnFaders) return;
    _gainOnFaders = false;
    gainInHand.value = null;
    store.setGainFadersActive(false);
    final focus = readoutFocus.value;
    if (focus.control == MixerReadoutControl.gain) {
      readoutFocus.value = (
        key: focus.key,
        control: MixerReadoutControl.volume,
      );
    }
    notifyListeners();
  }

  /// Another mix or connection puts its levels on the faders.
  void _checkGain() {
    if (_gainOnFaders &&
        (!connected ||
            !store.gainFadersOffered ||
            _gainMix != store.mixerFaderDestination)) {
      endGain();
    }
  }

  void endSpill() {
    if (_spill == null) return;
    _restoreSpill();
    // Another mix can have been opened meanwhile.
    _followMix();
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
    return strips
        .where((s) {
          final pair = _linkedPair(s.ch);
          return pair == null ||
              pair.last != s.ch ||
              !present.contains(pair.first);
        })
        .toList(growable: false);
  }

  /// Saved keys resolved to visible live strips in saved order. Unknown keys
  /// (the mixer changed since the page was saved) are ignored.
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

  /// Pages, strips and surface as shown now, including an unfinished edit.
  MixerSetup get setup =>
      edit._draft ?? PrefsService.instance.layoutOf(mixerScope);
  SurfaceLayout get surface {
    if (!edit.active && !store.mixerIdentified) {
      // Without a mixer every key keeps the place it had with the last one.
      final prefs = PrefsService.instance;
      if (prefs.lastMixerScope case final last?) {
        return prefs.layoutOf(last).surface(last);
      }
    }
    return setup.surface(mixerScope);
  }


  /// The page on the mixer. The choice belongs to this mixer, so another one
  /// never inherits it.
  MixerLayer get activeLayer {
    final selection = PrefsService.instance.mixerSelection(mixerScope);
    if (selection != null && selection.startsWith(_layerSelectionPrefix)) {
      final page = setup.page(
        mixerScope,
        selection.substring(_layerSelectionPrefix.length),
      );
      if (page != null) return page;
    }
    final bank = store.banks
        .where((bank) => bank.key == store.bank)
        .firstOrNull;
    return _bankPage(store.bank, bank?.label ?? 'All');
  }

  MixerLayer _bankPage(String key, String label) =>
      setup.builtIn(mixerScope, key) ?? MixerLayer.bank(key, label, mixerScope);

  /// Every page of this mixer in the order the sidebar shows them.
  List<({String key, MixerLayer page})> get pages {
    final banks = [
      for (final bank in store.banks)
        (key: bank.key, page: _bankPage(bank.key, bank.label)),
    ];
    final own = [
      for (final page in setup.pagesFor(mixerScope))
        (key: '$_layerSelectionPrefix${page.id}', page: page),
    ];
    final all = surface.layersFirst ? [...own, ...banks] : [...banks, ...own];
    final order = surface.pageOrder;
    return [
      for (final key in order) ...all.where((page) => page.key == key),
      ...all.where((page) => !order.contains(page.key)),
    ];
  }

  /// The page that comes with the mixer and has every channel on it.
  bool get onFullPage {
    final page = activeLayer;
    return page.builtIn &&
        page.followsBank &&
        store.bank == store.banks.firstOrNull?.key;
  }

  /// The pages to choose from. A hidden one is there while it is open, and one
  /// without a channel for the open mix is not.
  List<({String key, MixerLayer page})> get shownPages => [
    for (final entry in openPages)
      if (hasContentNow(entry.key, entry.page)) entry,
  ];

  /// The pages to choose from in any mix, which keep their places.
  List<({String key, MixerLayer page})> get openPages {
    final open = selectionKey;
    return [
      for (final entry in pages)
        if (entry.key == open || !entry.page.hidden) entry,
    ];
  }

  /// Whether a page is there to choose in the open mix.
  bool hasContentNow(String key, MixerLayer page) =>
      !store.sendsOnFaders ||
      store.engine.clientPolicy?.waiting == true ||
      edit.active ||
      key == selectionKey ||
      hasContent(page);

  /// Whether [page] has something to show in the open mix.
  bool hasContent(MixerLayer page) {
    final layout = page.builtIn
        ? null
        : page.arrangementFor(store.musicianEndpoint);
    if (layout != null) return layout.tiles.any(hasPiece);
    final keys = _pageKeys(page).toSet();
    return store.engine.strips.any(
      (strip) =>
          keys.contains(strip.key) &&
          strip.key != 'main' &&
          store.isMixerStripVisible(strip) &&
          store.accessTargetAllowed(strip.key),
    );
  }

  /// The page that was left for one with channels for the open mix.
  ({String scope, String from, String to})? _beforeMix;
  String? _followedMix;

  /// A mix opens on a page with channels that send to it. The main mix goes
  /// back to the page before, unless another one was opened since.
  void _followMix() {
    if (!_pagesReady ||
        store.lastKnown ||
        edit.active ||
        _spill != null ||
        _restoringSelection ||
        _restoredSelectionToken == null ||
        _followedMix == store.selectedMixId) {
      return;
    }
    if (!store.sendsOnFaders) {
      _followedMix = store.selectedMixId;
      final before = _beforeMix;
      _beforeMix = null;
      if (before != null &&
          before.scope == mixerScope &&
          before.to == selectionKey &&
          pages.any((entry) => entry.key == before.from)) {
        _showPage(before.from);
      }
      return;
    }
    final open = selectionKey;
    if (!hasContent(activeLayer)) {
      final next = pages
          .where((entry) => !entry.page.hidden && hasContent(entry.page))
          .firstOrNull;
      // The sends may not be known yet.
      if (next == null) return;
      final before = _beforeMix;
      _beforeMix = (
        scope: mixerScope,
        from: before != null && before.scope == mixerScope && before.to == open
            ? before.from
            : open,
        to: next.key,
      );
      _followedMix = store.selectedMixId;
      _showPage(next.key);
      return;
    }
    _followedMix = store.selectedMixId;
  }

  /// Without opening a channel, which could close what is on screen.
  void _showPage(String key) {
    unawaited(_rememberSelection(key));
    if (!key.startsWith(_layerSelectionPrefix)) store.setBank(key);
  }

  /// [strips] with the empty places of [page] between them.
  List<MixerChannel> _spaced(List<MixerChannel> strips, MixerLayer page) {
    if (page.followsBank || !page.channelKeys.any(isSpace)) return strips;
    final spaced = [...strips];
    var at = 0;
    for (final key in page.channelKeys) {
      if (isSpace(key)) {
        spaced.insert(at++, space(key));
        continue;
      }
      final index = spaced.indexWhere((channel) => channel.key == key);
      if (index >= at) at = index + 1;
    }
    return spaced;
  }

  static final _noMeter = ValueNotifier<double>(0);
  MixerChannel space(String key) => MixerChannel(
    key: key,
    name: 'Space',
    number: '',
    channel: null,
    artwork: 0,
    fader: 0,
    pan: 0,
    muted: false,
    solo: false,
    selected: false,
    master: false,
    meter: _noMeter,
    params: const {},
  );

  bool get isCustomLayerActive => _spill == null && !activeLayer.builtIn;

  StripKind stripKind(MixerChannel ch) {
    if (ch.master) return StripKind.main;
    final channel = ch.channel;
    return channel == null ? StripKind.input : _kindOf(channel);
  }

  StripKind _kindOf(int channel) {
    final family = store.engine.topology.where((row) {
      final first = (row['first'] as num).toInt();
      return channel >= first &&
          channel < first + (row['count'] as num).toInt();
    }).firstOrNull;
    return family == null || family['kind'] == 'in' || family['kind'] == 'ret'
        ? StripKind.input
        : StripKind.bus;
  }

  StripLayout stripLayout(StripKind kind) =>
      activeLayer.strips[kind] ?? setup.strip(kind);

  /// The channels of the open page that show other parts than their type of
  /// strip, and all that is shown on each type, with what they were read from.
  (Object, _OwnStrips)? _ownStripsRead;
  _OwnStrips get _ownStrips {
    final page = activeLayer;
    if (page.channelStrips.isEmpty) return _noOwnStrips;
    final from = (
      contentRevision,
      store.musicianEndpoint,
      page.id,
      page.channelStrips,
      setup,
    );
    if (_ownStripsRead case (final read, final strips)? when read == from) {
      return strips;
    }
    final channels = <String, StripLayout>{};
    final room = <StripKind, StripLayout>{};
    // A strip that is a piece of its page has a box of its own.
    if (page.arrangementFor(store.musicianEndpoint) == null) {
      final here = {..._pageKeys(page), ...surface.pins};
      for (final strip in store.engine.strips) {
        final own = page.channelStrips[strip.key];
        if (own == null || !here.contains(strip.key)) continue;
        final kind = _kindOf(strip.ch);
        final layout = stripLayout(kind).withParts(own);
        channels[strip.key] = layout;
        final other = room[kind] ?? stripLayout(kind);
        final sends = {
          for (final send in stripSends(other)) send.key,
          for (final send in stripSends(layout)) send.key,
        };
        room[kind] = other.including(layout, sends: [...sends]);
      }
    }
    final strips = (channels: channels, room: room);
    _ownStripsRead = (from, strips);
    return strips;
  }

  StripLayout _layoutFor(String key, StripKind kind) =>
      _ownStrips.channels[key] ?? stripLayout(kind);

  /// What the strip of [ch] shows on the open page.
  StripLayout layoutOf(MixerChannel ch) => ch.master
      ? stripLayout(StripKind.main)
      : _layoutFor(ch.key, stripKind(ch));

  /// All that any strip of [kind] shows on the open page. They all keep room
  /// for it, so the faders stay side by side.
  StripLayout stripRoom(StripKind kind) =>
      _ownStrips.room[kind] ?? stripLayout(kind);

  /// Whether [ch] has anything in [row] that this client may use.
  bool stripHas(MixerChannel ch, StripElement row, {bool personal = false}) {
    if (row == StripElement.fader || row == StripElement.nameplate) return true;
    final main = ch.master, at = main ? -1 : ch.channel;
    if (at == null) return false;
    return switch (row) {
      StripElement.mute =>
        store.muteOpen(at) &&
            (main
                ? store.showMasterMute
                : store.stripOffers(at, 'mute') &&
                    // A musician has no use for a mute that belongs to the
                    // channel.
                    (!personal || store.surfaceMuteOffered(at))),
      StripElement.solo =>
        !personal &&
            (!main || store.showMasterSolo) &&
            !store.controlLocked(at, 'solo') &&
            (store.stripOffers(at, 'solo') ||
                store.controlReadyNote(at).value & 8 != 0),
      StripElement.pan =>
        !main &&
            store.surfacePanOffered(at) &&
            (store.sendsOnFaders || !store.controlLocked(at, 'pan')),
      StripElement.processing when main && store.stripSendMaster => true,
      _ => !personal && edit.hasRow(ch, row),
    };
  }

  /// The rows that no strip of this mixer has for this client in any mix, with
  /// what they were read from.
  (Object, Set<StripElement>)? _absent;
  Set<StripElement> get absentRows {
    final from = (contentRevision, activeLayer, setup);
    if (_absent case (final read, final rows)? when read == from) return rows;
    bool ever(MixerChannel ch, StripElement row) =>
        stripHas(ch, row) ||
        const {
              StripElement.mute,
              StripElement.solo,
              StripElement.pan,
            }.contains(row) &&
            edit.hasRow(ch, row) &&
            !store.controlLocked(ch.master ? -1 : ch.channel!, row.name);
    final rows = {
      for (final row in emptyRows(const []))
        if (!(layoutOf(master).shows(row) && ever(master, row)) &&
            !store.engine.strips.any(
              (strip) =>
                  strip.key != 'main' &&
                  strip.key != store.masterProcessingTarget &&
                  _layoutFor(strip.key, _kindOf(strip.ch)).shows(row) &&
                  ever(_channel(strip), row),
            ))
          row,
    };
    _absent = (from, rows);
    return rows;
  }

  /// The parts of the processing row that no strip but the main one has, with
  /// what they were read from.
  (Object, Set<StripPreview>)? _absentParts;
  Set<StripPreview> get absentPreviews {
    final from = (contentRevision, store.contentRevision, setup);
    if (_absentParts case (final read, final parts)? when read == from) {
      return parts;
    }
    final engine = store.engine;
    final parts = {
      if (engine.capsReady)
        for (final part in StripPreview.values)
          if (!engine.strips.any(
            (strip) =>
                strip.key != 'main' &&
                strip.key != store.masterProcessingTarget &&
                edit.offersPreview(part, _kindOf(strip.ch), strip.ch),
          ))
            part,
    };
    // A main strip alone keeps what it has.
    if (parts.length == StripPreview.values.length) parts.clear();
    _absentParts = (from, parts);
    return parts;
  }

  /// The rows in which none of [strips] has anything.
  Set<StripElement> emptyRows(
    Iterable<MixerChannel> strips, {
    bool personal = false,
  }) {
    final empty = {...StripElement.values}
      ..removeAll(const [
        StripElement.fader,
        StripElement.nameplate,
        StripElement.meter,
      ]);
    for (final ch in strips) {
      if (ch.spacer || ch.unavailable != null) continue;
      final layout = personal ? null : layoutOf(ch);
      empty.removeWhere(
        (row) =>
            layout?.shows(row) != false && stripHas(ch, row, personal: personal),
      );
      if (empty.isEmpty) break;
    }
    return empty;
  }

  /// The mixes the sends row of [layout] shows, as far as this mixer has them.
  List<StripSend> stripSends(StripLayout layout) {
    if (!layout.shows(StripElement.sends)) return const [];
    final all = store.stripSends;
    final chosen = [
      for (final send in all)
        if (layout.sends.contains(send.key)) send,
    ];
    return chosen.isEmpty ? all.take(1).toList() : chosen;
  }

  static const _layerSelectionPrefix = 'layer:';

  /// Key of the page on the mixer: `layer:<id>` or a bank key.
  String get selectionKey {
    final page = activeLayer;
    return page.builtIn ? store.bank : '$_layerSelectionPrefix${page.id}';
  }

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

  /// Why a channel saved on a page is not on screen now.
  String missingReason(String key) {
    final strip = store.engine.strips.where((s) => s.key == key).firstOrNull;
    if (strip == null) return 'Not on this mixer';
    if (!store.accessTargetAllowed(key)) return 'Limited for you';
    if (!store.engine.hasConnector(strip.ch)) return noInputReason;
    return store.sendsOnFaders
        ? 'No send to ${store.masterName}'
        : 'No fader here';
  }

  /// The strips of any page, for its picture. Linked channels show once.
  List<MixerChannel> channelsOf(MixerLayer page) => _spaced(
    _collapseLinked(
      _resolveKeys(
        _pageKeys(page),
      ).where((s) => store.accessTargetAllowed(s.key)).toList(),
    ).map(_channel).toList(),
    page,
  );

  /// The strips of these keys that this device may use.
  List<MixerChannel> stripsOf(Iterable<String> keys) => _collapseLinked(
    _resolveKeys(
      keys,
    ).where((s) => store.accessTargetAllowed(s.key)).toList(),
  ).map(_channel).toList();

  /// The strip of a piece, or null when it has none here. A linked channel is
  /// the strip of its pair.
  MixerChannel? pieceStrip(String key) {
    final strip = _pieceStrip(key);
    return strip == null ? null : _channel(strip);
  }

  /// Looks only at the strips it is about. A page asks for each of its pieces
  /// every time it is built.
  Strip? _pieceStrip(String key) {
    final engine = store.engine;
    for (final name in edit._withPeer(key)) {
      if (name == 'main') continue;
      final strip = engine.strips.where((s) => s.key == name).firstOrNull;
      if (strip == null || !store.accessTargetAllowed(name)) continue;
      if (!engine.hasConnector(strip.ch)) return null;
      if (store.isMixerStripVisible(strip)) return strip;
    }
    return null;
  }

  /// The strip with this key for a button, or why there is none. The main strip
  /// belongs to the selected mix, but not the [send] of an output.
  (MixerChannel?, String?) buttonStrip(String key, {bool send = false}) {
    if (!send && key == store.masterProcessingTarget) return (master, null);
    final strip = store.engine.strips.where((s) => s.key == key).firstOrNull;
    // The main mix has no strip on some mixers.
    final main = store.busRows
        .where((row) => row.id == key && row.role == MixerBusRole.main)
        .firstOrNull;
    if (strip == null) {
      return !send && main != null && store.accessTargetAllowed(key)
          ? (null, 'Choose ${main.name} first')
          : (null, 'Not on this mixer');
    }
    if (!store.accessTargetAllowed(key)) return (null, 'Limited for you');
    if (!store.engine.hasConnector(strip.ch)) return (null, noInputReason);
    if (!send && main != null) return (null, 'Choose ${main.name} first');
    return (_channel(strip), null);
  }

  /// Every channel a page can have.
  List<MixerChannel> get pageOptions =>
      _collapseLinked(_resolveKeys([for (final row in layerChannels) row.key]))
          .map(_channel)
          .toList();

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
    return _collapseLinked(_resolveKeys(resolved)).map(_channel).toList();
  }

  List<Strip> get _viewMembers {
    final entry = _spill;
    if (entry is ControlGroupSpill) {
      final keys = store.controlGroupMembers(entry.key)?.toSet() ??
          const <String>{};
      return [
        for (final strip in store.engine.strips)
          if (keys.contains(strip.key)) strip,
      ];
    }
    if (entry is MonitorSpill) {
      final byKey = {for (final strip in store.engine.strips) strip.key: strip};
      final members = entry.menu
          .levelKeys(entry.group.strips)
          .expand(entry.menu.levelScope)
          .map((key) => byKey[key])
          .toList();
      return members.contains(null) ? const [] : members.cast<Strip>();
    }
    final layer = activeLayer;
    if (layer.followsBank) {
      return store.strips.where((s) => s.key != 'main').toList(growable: false);
    }
    return _resolveKeys(_pageKeys(layer));
  }

  int get muteGroupCount => store.engine.muteGroupCount;

  /// The mute groups this device may use.
  List<int> get openMuteGroups => [
    for (var group = 0; group < muteGroupCount; group++)
      if (muteGroupOpen(group)) group,
  ];

  bool muteGroupOpen(int group) {
    final policy = store.engine.clientPolicy;
    return policy?.waiting == true ||
        policy?.allowMain != false &&
            store.accessTargetAllowed(
              'mgroup/${(group + 1).toString().padLeft(2, '0')}',
            );
  }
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
      _effectiveStrips.map(_channel).toList(growable: false);

  /// What the mixer draws: the channels and the empty places between them.
  List<MixerChannel> get placed =>
      _spill == null ? _spaced(channels, activeLayer) : channels;

  /// Personal monitors follow the complete routable roster independently
  /// of the engineer's bank, layer or page. No master is part of this list.
  /// The musician's own channel comes first.
  List<Strip> get _monitorSources {
    final unseen = _unseen, me = monitorMe;
    final shown = [
      for (final strip in _monitorRoster)
        if (!unseen.contains(strip.key)) strip,
    ];
    final own = shown.indexWhere((strip) => strip.key == me);
    if (own > 0) shown.insert(0, shown.removeAt(own));
    return shown;
  }

  MixerChannel _monitorChannel(Strip strip, {required bool selected}) =>
      _channel(
        strip,
        selected: selected,
        monitor: true,
        nameOverride: strip.key == monitorMe ? 'Me' : null,
      );

  /// The channel of the musician in the open mix, or null. Until one is chosen
  /// or a fader was used it is the only one with the name of the mix or of who
  /// joined.
  String? get monitorMe {
    final chosen =
        surface.me[store.mixerFaderDestination] ?? _heldMe[_monitorMix];
    if (chosen == null) return _namedMe;
    return _monitorRoster.any((strip) => strip.key == chosen) ? chosen : null;
  }

  (String, String) get _monitorMix => (mixerScope, store.mixerFaderDestination);

  /// What [monitorMe] was when a fader of the mix was first used, '' for none.
  /// New names do not move the faders under the fingers after that.
  final Map<(String, String), String> _heldMe = {};

  void _holdMe() {
    if (surface.me.containsKey(store.mixerFaderDestination) ||
        _heldMe.containsKey(_monitorMix)) {
      return;
    }
    final me = _namedMe;
    _heldMe[_monitorMix] = me ?? '';
    // Another channel may still turn out to have the same name.
    if (me != null && store.engine.loadProgress?.finished != false) {
      unawaited(setMonitorMe(me));
    }
  }

  String? get _namedMe {
    final roster = [
      for (final strip in _monitorRoster) (strip.key, _nameWords(strip.name)),
    ];
    for (final name in [
      sendsOnFadersBusName ?? '',
      PrefsService.instance.joinName,
    ]) {
      final words = _nameWords(name);
      if (words.isEmpty) continue;
      // The whole name tells two people with the same first name apart.
      final whole = roster.where((row) => listEquals(row.$2, words));
      if (whole.length == 1) return whole.single.$1;
      final (first, number) = words.first;
      if (first.length < 2) continue;
      final same = roster.where(
        (row) => row.$2.any(
          (word) =>
              word.$1 == first &&
              (word.$2 == number || word.$2.isEmpty || number.isEmpty),
        ),
      );
      if (same.length == 1) return same.single.$1;
    }
    return null;
  }

  /// The words of a name, each with the number after it, without the ones that
  /// only say that it is a mix.
  static List<(String, String)> _nameWords(String name) => [
    for (final match in _word.allMatches(name.toLowerCase()))
      if (!_mixWords.contains(match[1])) (match[1]!, match[2]!),
  ];

  static final _word = RegExp(r'(\p{L}+)[\s_-]*(\d*)', unicode: true);
  static const _mixWords = {
    'mix',
    'bus',
    'aux',
    'send',
    'monitor',
    'mon',
    'wedge',
    'iem',
    'ear',
    'ears',
  };

  /// Sets [monitorMe]. Null is for none, also where a name fits.
  Future<void> setMonitorMe(String? key) => _saveMonitor(
    surface.copyWith(
      me: {...surface.me, store.mixerFaderDestination: key ?? ''},
    ),
  );

  /// Channels that were taken out of the mix a musician has open.
  List<String> get _unseen =>
      surface.unseen[store.mixerFaderDestination] ?? const [];

  /// Every channel a musician can have in this mix, and whether it shows.
  List<({MixerChannel channel, bool shown})> get monitorOptions => [
    for (final strip in _monitorRoster)
      (
        channel: _channel(strip, monitor: true),
        shown: !_unseen.contains(strip.key),
      ),
  ];

  /// Show or hide [keys] in the mix a musician has open.
  Future<void> showMonitorSources(Iterable<String> keys, bool on) {
    final group = {for (final key in keys) ...edit._withPeer(key)};
    final next = {
      ...surface.unseen,
      store.mixerFaderDestination: [
        for (final key in {..._unseen, if (!on) ...group})
          if (!on || !group.contains(key)) key,
      ],
    }..removeWhere((_, keys) => keys.isEmpty);
    return _saveMonitor(surface.copyWith(unseen: next));
  }

  Future<void> _saveMonitor(SurfaceLayout layout) async {
    if (edit.active) return edit.surface(layout);
    await PrefsService.instance.saveLayout(
      setup.withSurface(mixerScope, layout),
      mixerScope,
    );
  }

  List<Strip> get _monitorRoster {
    if (sendsOnFadersBusName == null) return const [];
    final strips = store.assignmentStrips
        .where(store.isMixerStripVisible)
        .where((s) => store.accessTargetAllowed(s.key))
        .where((s) => store.faderLockedReason(s.ch) == null)
        .toList();
    final ids = strips.map((s) => s.ch).toSet();
    return strips.where((s) {
      final pair = _linkedPair(s.ch);
      return pair == null || (pair.first == s.ch && ids.contains(pair.last));
    }).toList();
  }

  /// Whether a channel of the own mix has a pan. All strips then keep its row.
  bool get personalPan => _monitorSources.any(
    (s) => store.controlReadyNote(s.ch).value & 4 != 0,
  );

  /// Whether a musician may move the level of the mix itself.
  bool get personalMaster => store.faderLockedReason(-1) == null;

  List<MixerChannel> get personalChannels {
    final visible = _monitorSources;
    final key =
        _monitorKey == 'master' && personalMaster ||
            visible.any((s) => s.key == _monitorKey)
        ? _monitorKey
        : visible.firstOrNull?.key;
    return [
      for (final s in visible)
        _monitorChannel(s, selected: s.key == key),
    ];
  }

  String get layerEmptyMessage =>
      '“${activeLayer.name}” has no channels to show.';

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
    final index =
        strip.ch - (family['first'] as num).toInt() + firstStripNumber(family);
    if (family['kind'] == 'in') return '$index';
    // Short beside a name. Without one, the name tells which FX strip it is.
    return switch (family['key']) {
      'fxret' || 'fxsnd' => 'FX $index',
      _ => store.engine.placeOf(strip),
    };
  }

  /// All strips with a name, by kind, in the order of the mixer.
  List<NamedStrips> get namedStrips {
    final groups = <String, List<NamedStrip>>{};
    for (final strip in store.assignmentStrips) {
      if (!store.accessTargetAllowed(strip.key)) continue;
      final family = store.engine.topology.where((row) {
        final first = (row['first'] as num).toInt();
        return strip.ch >= first &&
            strip.ch < first + (row['count'] as num).toInt();
      }).firstOrNull;
      final title = family == null || family['kind'] == 'in'
          ? 'Channels'
          : '${family['label'] ?? 'Strips'}';
      (groups[title] ??= []).add((
        channel: strip.ch,
        number: _singleNumber(strip),
        name: _channel(strip).name,
        named:
            !store.identityPending(strip.ch, 'name') &&
            store.engine.givenName(strip).isNotEmpty,
      ));
    }
    return [
      for (final MapEntry(:key, :value) in groups.entries)
        (title: key, strips: value),
    ];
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
        (store.identityPending(s.ch, 'name')
            ? _stripNumber(s)
            : store.engine.stripName(s)),
    named: nameOverride != null || store.engine.givenName(s).isNotEmpty,
    rememberedName: nameOverride == null ? store.rememberedName(s) : null,
    number: _stripNumber(s),
    channel: s.ch,
    artwork: demo ? s.ch.clamp(0, 7) : -1,
    colorChoice: store.channelColorChoice(s.ch),
    colorPending: store.identityPending(s.ch, 'color'),
    icon: _icon(s.ch),
    fader: levelOverride ?? store.mixerFaderOf(s.ch).value,
    pan: store.panOf(s.ch),
    muted: store.muteOf(s.ch).value,
    solo: store.soloOf(s.ch),
    selected: selected ?? _selectedKey == s.key,
    master: false,
    meter: store.meterOf(s.ch),
    metered: store.engine.hasMeter(s.ch),
    reduction: store.reductionOf(s.ch),
    eqStrip: monitor ? null : s.ch,
    params: monitor
        ? const {}
        : {
            ..._shownParams(s.ch),
            // Gain edits are optimistic; engine snapshots lag behind the drag.
            if (store.channelIndex == s.ch && store.paramNum('gain') != null)
              'gain': store.paramNum('gain')!,
            if (store.engine.grGate.containsKey(s.ch))
              'gate_gr': store.engine.grGate[s.ch]!,
            if (store.engine.grComp.containsKey(s.ch))
              'comp_gr': store.engine.grComp[s.ch]!,
          },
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
      rememberedName: store.rememberedMasterName,
      number: target == 'main'
          ? 'LR'
          : (busNumber ?? mainNumber)?.toString() ?? store.masterName,
      channel: null,
      artwork: 8,
      icon: strip == null
          ? const ResolvedChannelIcon(ChannelIconSelection.followProvider())
          : _icon(strip.ch),
      colorChoice: strip != null ? store.channelColorChoice(strip.ch) : null,
      colorPending: strip != null && store.identityPending(strip.ch, 'color'),
      fader: store.masterFader,
      pan: 0,
      muted: store.masterMuted,
      solo: store.soloOf(-1),
      selected: (personalMix ? _monitorKey : _selectedKey) == 'master',
      master: true,
      meter: store.masterMeter,
      metered: store.engine.hasOutputMeter(target),
      // -1 stands for a main output that has no strip.
      reduction: store.reductionOf(strip?.ch ?? -1),
      eqStrip: strip?.ch ?? -1,
      params: strip == null
          ? const {}
          : _shownParams(strip.ch),
    );
  }

  /// The values that a strip shows from [MixerChannel.params]. A mixer has
  /// hundreds of them for each channel.
  Map<String, Object> _shownParams(int ch) {
    final all = store.engine.params[ch];
    if (all == null) return const {};
    return {
      for (final name in const ['gain', 'phantom', 'gate_gr', 'comp_gr'])
        name: ?all[name],
    };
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

  /// A strip was chosen from another screen and is not in view yet.
  bool revealPending = false;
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
      (key) => current[key] == true && previous[key] != true,
    );
    if (current.containsValue(null)) {
      final split = current.keys
          .where((key) => current[key] == null)
          .singleOrNull;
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
    final next =
        visible.where((s) => s.key == _selectedKey).firstOrNull ??
        visible.firstOrNull;
    if (next == null) return;
    final index = _memberPageIndex(next);
    if (index < 0) return;
    _rememberMember(next.ch);
    _selectedKey = next.key;
    readoutFocus.value = (key: next.key, control: MixerReadoutControl.volume);
    _followRevision++;
  }

  /// Counts every change except which strip is selected, so strips that did
  /// not gain or lose the selection can stay as they are.
  int get contentRevision => _contentRevision;
  int _contentRevision = 0;
  int _storeRevision = -1;

  @override
  void notifyListeners() {
    _contentRevision++;
    super.notifyListeners();
  }

  void _notifySelection() {
    if (_storeRevision != store.contentRevision) {
      _storeRevision = store.contentRevision;
      notifyListeners();
    } else {
      super.notifyListeners();
    }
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
    _checkGain();
    edit._checkMixer();
    choice._checkMixer();
    if (_driver != store.engine.driver) {
      _driver = store.engine.driver;
      _selectedKey = null;
      _monitorKey = null;
      readoutFocus.value = _noFocus;
      _restoredSelectionToken = null;
    }
    _maybeRestoreSelection();
    _sanitizeSelection();
    _followMix();
    _followSolo();
    _alignPageSelection();
    _notifySelection();
  }

  /// Whether the mixer has said which one it is and which pages it has.
  bool get _pagesReady {
    final engine = store.engine;
    return engine.driver == 'sim'
        ? engine.connected && engine.strips.isNotEmpty
        : engine.connected &&
              engine.capsReady &&
              store.mixerIdentified &&
              store.banks.isNotEmpty;
  }

  /// What the open page draws besides its names, colors and faders. Worked
  /// out once for each page.
  Object? _pageKey;
  List<(int, String)> _pageValues = const [];
  int _pageSeen = -1;
  final _pageStill = Stopwatch();

  /// How much the previews may keep a page waiting that is complete but for
  /// them. A mixer does not have every value that its model could have.
  static const _previewPatience = Duration(milliseconds: 400);

  /// The same for a fader or name that the mixer left unanswered. It shows as
  /// not read then.
  static const _answerPatience = Duration(milliseconds: 1500);

  /// Whether the open page has everything it shows, and how much of that it
  /// has. [onScreen] are the strips in sight, whose previews count as well.
  ({bool read, double part}) pageLoad({
    required bool personalMix,
    Iterable<int> onScreen = const [],
  }) {
    final engine = store.engine;
    if (!_pagesReady ||
        _restoringSelection ||
        _restoredSelectionToken != '${engine.session}:${store.mixerScope}') {
      return (read: false, part: 0);
    }
    final master = _masterStrip;
    final strips = personalMix ? _monitorSources : _effectiveStrips;
    final all = [...strips, ?master];
    var read = 0, of = 0;
    void count(bool pending) {
      of++;
      if (!pending) read++;
    }

    for (final strip in strips) {
      count(store.mixerFaderPending(strip.ch));
    }
    for (final strip in all) {
      count(store.identityPending(strip.ch, 'name'));
      count(store.identityPending(strip.ch, 'color'));
    }
    final needed = read == of;
    final sight = {...onScreen, ?master?.ch};
    final key = (
      _restoredSelectionToken,
      identityHashCode(engine.parameterMetadata),
      selectionKey,
      store.selectedMixId,
      all.length,
      sight.join(','),
    );
    if (_pageKey != key) {
      _pageKey = key;
      _pageSeen = -1;
      _pageValues = [
        for (final strip in all) ...[
          for (final field in const ['mute', 'pan', 'icon'])
            if (store.identityPending(strip.ch, field)) (strip.ch, field),
          if (sight.contains(strip.ch))
            for (final field in store.previewValues(strip.ch))
              (strip.ch, field),
        ],
      ];
    }
    for (final (ch, field) in _pageValues) {
      count(!engine.valueKnown(ch, field));
    }
    for (final ch in sight) {
      count(store.preampReading(ch));
    }
    if (read != _pageSeen) {
      _pageSeen = read;
      _pageStill
        ..reset()
        ..start();
    }
    return (
      read:
          needed &&
          (read == of ||
              engine.loadProgress?.finished == true ||
              _pageStill.elapsed > _previewPatience) ||
          engine.loadProgress?.namesReady == true &&
              _pageStill.elapsed > _answerPatience,
      part: of == 0 ? 1 : read / of,
    );
  }

  /// Restore the saved layer/view for this exact mixer connection once the
  /// provider has advertised its capabilities. Nothing is written to the
  /// mixer: only the UI selection and local prefs change.
  void _maybeRestoreSelection() {
    if (_disposed || _restoringSelection) return;
    if (!_pagesReady) return;
    final engine = store.engine;
    final scope = store.mixerScope;
    if (!_keepMixerView(scope)) return;
    final token = '${engine.session}:$scope';
    if (_restoredSelectionToken == token) return;
    _restoredSelectionToken = token;
    unawaited(_restoreSelection(scope));
  }

  /// A view stored in the mixer that was in use becomes a page with the same
  /// channels. False while the mixer has not reported them all.
  bool _keepMixerView(String scope) {
    final prefs = PrefsService.instance;
    final leaf = RegExp(r'^view:(view[1-9][0-9]*_assign)$')
        .firstMatch(prefs.mixerSelection(scope) ?? '')?[1];
    if (leaf == null) return true;
    final strips = store.savedMixerView(leaf);
    if (strips == null) return false;
    if (strips.isEmpty) return true;
    _restoringSelection = true;
    unawaited(() async {
      try {
        final page = MixerLayer(
          id: MixerLayer.newId(),
          name: store.mixerViewLabel(leaf),
          channelKeys: [for (final strip in strips) strip.key],
          scope: scope,
        );
        await prefs.saveLayout(
          prefs.layoutOf(scope).withPage(page),
          scope,
        );
        await prefs.setMixerSelection(
          scope,
          '$_layerSelectionPrefix${page.id}',
        );
      } catch (error) {
        debugPrint('Could not keep the mixer view: $error');
        _restoredSelectionToken = '${store.engine.session}:$scope';
      } finally {
        _restoringSelection = false;
      }
      if (!_disposed) _changed();
    }());
    return false;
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
        if (setup.page(scope, id) == null) {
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
      // Restore selection is UI-only. Do not open/focus a channel: opening a
      // strip can send a focus command to the desk, and a saved view must not
      // write mixer state or routing when it is restored.
      _selectedKey = channels.firstOrNull?.key;
      readoutFocus.value = _noFocus;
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
    if (_disposed ||
        _restoringSelection ||
        _sanitizingSelection ||
        !store.mixerIdentified ||
        !_pagesReady) {
      return;
    }
    // A mixer view that is still being read is not lost yet.
    if (_restoredSelectionToken == null) return;
    final banks = store.banks;
    if (banks.isEmpty) return;
    final key = PrefsService.instance.mixerSelection(mixerScope);
    if (key != null && key.startsWith(_layerSelectionPrefix)) {
      final id = key.substring(_layerSelectionPrefix.length);
      if (setup.page(mixerScope, id) != null) return;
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
    if (prefs.mixerSelection(mixerScope) == key) return;
    await prefs.setMixerSelection(mixerScope, key);
  }

  /// Layer prefs changed (possibly from Settings while the mixer is open):
  /// clamp the page to the new source and drop a selection the layer cannot
  /// resolve. Prefs notifies on every preference write, so this stays cheap
  /// and never writes prefs back (no notify loop).
  void _editChanged() => notifyListeners();

  void _layersChanged() {
    if (_disposed) return;
    edit._checkSaved();
    _sanitizeSelection();
    _followSolo(reset: true);
    _checkSpill();
    _alignPageSelection();
    notifyListeners();
  }

  bool get canOpenMasterProcessing => store.outputProcessingControls.any(
    (control) =>
        control.target == store.masterProcessingTarget &&
        store.destinationControlIsCurrent(control),
  );

  /// The strip of the open output, on mixers that show it as a channel.
  int? get _masterPage {
    final strip = _masterStrip;
    return strip != null &&
            mixerProviderPolicy(store.engine.driver).masterChannelProcessing &&
            store.hasStripEq(strip.ch)
        ? strip.ch
        : null;
  }

  /// Whether the open output has a page.
  bool get masterOpens =>
      store.accessFamilyAllowed(AccessFamily.masterDsp) &&
      store.accessTargetAllowed(store.masterProcessingTarget) &&
      (canOpenMasterProcessing ||
          _masterPage != null ||
          store.outputTargets.containsKey(store.masterProcessingTarget));

  String get masterProcessingUnavailableReason {
    if (!store.accessFamilyAllowed(AccessFamily.masterDsp) ||
        !store.accessTargetAllowed(store.masterProcessingTarget)) {
      return 'EQ and dynamics of outputs are limited on this device.';
    }
    return 'This mixer has no EQ or dynamics for ${store.masterName}.';
  }

  /// Of the main output where no other [output] is given.
  String? outputSurfaceFor(ChannelTab tab, {String? output}) {
    final target = output ?? store.masterProcessingTarget;
    final surfaces = store.outputProcessingControls
        .where((c) => c.target == target)
        .map((c) => c.surface);
    return switch (tab) {
      ChannelTab.eq =>
        surfaces.contains('output_peq') ? 'output_peq' : 'output_geq',
      ChannelTab.comp => 'output_comp',
      ChannelTab.input => 'output_controls',
      ChannelTab.gate => null,
    };
  }

  /// Whether the page of [channel] has more than its fader.
  bool opens(MixerChannel channel) {
    final strip = channel.channel;
    return channel.master || strip == null || store.stripOpens(strip);
  }

  bool hasProcessor(MixerChannel channel, ChannelTab tab) {
    if (channel.master && canOpenMasterProcessing) {
      final surface = outputSurfaceFor(tab);
      if (store.outputProcessingControls.any(
        (c) => c.target == store.masterProcessingTarget && c.surface == surface,
      )) {
        return true;
      }
      // Some mixers have the compressor of the output on its strip.
      final strip = masterIdentityChannel;
      return tab == ChannelTab.comp &&
          strip != null &&
          store.stripHasProcessor(strip, tab);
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
    final strip = canOpenMasterProcessing ? null : _masterPage;
    if (strip != null) {
      store.openChannel(strip);
      store.setTab(tab);
      return true;
    }
    if (!masterOpens) return false;
    store.setTab(tab);
    store.openOutputProcessing(target);
    return store.outputProcessingTarget == target;
  }

  void selectMonitorSource(MixerChannel channel) {
    if (sendsOnFadersBusName == null) return;
    _holdMe();
    if (_monitorKey == channel.key) return;
    _monitorKey = channel.key;
    notifyListeners();
  }

  /// Opens a page, by its key, in a window of its own. Null where the app has
  /// only one.
  ValueChanged<String>? onOpenWindow;

  /// Told of every channel that is selected here.
  void Function(String key)? onSelected;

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
    if (selectionChanged) {
      _notifySelection();
      if (channel.channel != null) onSelected?.call(channel.key);
    }
  }

  /// Mark the strip that is selected in another view of the same mixer.
  void selectLike(MixerController other) {
    _secondMembers
      ..clear()
      ..addAll(other._secondMembers);
    _selectedKey = other._selectedKey;
    readoutFocus.value = other.readoutFocus.value;
    _alignPageSelection();
    notifyListeners();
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
  Object get stripLayer =>
      (_memberScope, store.mixerLayerRevision, edit.active);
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

  FineFaderMove? beginFineFader(MixerChannel ch, Object scope, double initial) {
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
      _setLevel(
        ch,
        target.value,
        enteredDb: target.db,
        guard: current,
        reviewedMotion: true,
      );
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
    beginFineFader(
      ch,
      scope,
      initial,
    )?.call(increase ? .01 : -.01, nudge: increase);
  }

  // Typed dB entries can reach below the last painted mark. Do not turn
  // those finite values into a bottom-of-travel gesture.
  void setLevelDb(MixerChannel ch, double db) {
    if (!db.isFinite && db != double.negativeInfinity) return;
    final scope = faderScope(ch);
    bool current() => _faderCurrent(ch, scope);
    if (!current()) return;
    final position = store.mixerEntryPosition(
      ch.master ? null : ch.channel,
      db,
    );
    if (position == null) return;
    _setLevel(
      ch,
      position,
      enteredDb: db,
      guard: current,
      reviewedMotion: true,
    );
  }

  /// Sets a level without selecting the channel.
  void _setQuietly(MixerChannel ch, double db) {
    final scope = faderScope(ch);
    bool current() => _faderCurrent(ch, scope);
    final position = store.mixerEntryPosition(ch.channel, db);
    if (position == null || !current()) return;
    _setLevel(
      ch,
      position,
      enteredDb: db,
      guard: current,
      reviewedMotion: true,
      selectChannel: false,
    );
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
      if (!scope.native &&
          store.sendsOnFaders &&
          !scope.members.every(store.canEditMixerFader)) {
        return;
      }
      void apply(int index) {
        if (enteredDb != null && store.sendsOnFaders) {
          store.setMixerSendDb(
            index,
            enteredDb,
            guard: guard,
            reviewedMotion: reviewedMotion,
          );
        } else {
          store.setMixerFader(
            index,
            value,
            guard: guard,
            reviewedMotion: reviewedMotion,
          );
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
    final access = store.levelAccessEpoch;
    final relationships = engine.outputRelationships;
    final pair = ch.channel == null ? null : _linkedPair(ch.channel!);
    return (position) {
      if (store.engine.session != session ||
          store.mixerFaderDestination != destination ||
          store.levelAccessEpoch != access ||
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
              !(_linkedPair(channel) ?? [channel]).every(
                store.canEditMixerFader,
              )) {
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
    return canResetLevelToUnity(
      posToDb(live),
      muted: muted,
      min: range.first,
      max: range.last,
    );
  }

  void unity(MixerChannel ch, {required Object? scope}) {
    if (!_faderCurrent(ch, scope) || !canUnity(ch)) return;
    setPosition(ch, MixerFaderScale.positionForDb(0), scope: scope);
  }

  static const muteLockedReason = 'Mute locked. Hold it to unlock.';

  /// Both sides of a linked pair, as they mute together.
  Set<String> _muteLockKeys(MixerChannel ch) {
    final key = ch.master ? store.masterProcessingTarget : ch.key;
    final strips = store.engine.strips;
    final at = strips.where((s) => s.key == key).firstOrNull?.ch;
    final pair = store.engine.stereoPairs
        .where((pair) => pair.contains(at))
        .firstOrNull;
    return {
      key,
      if (pair != null && store.engine.params[at]?['link'] == true)
        for (final strip in strips)
          if (pair.contains(strip.ch)) strip.key,
    };
  }

  bool muteLocked(MixerChannel ch) {
    final locks = PrefsService.instance.muteLocks(mixerScope);
    return locks.isNotEmpty && _muteLockKeys(ch).any(locks.contains);
  }

  Future<void> setMuteLocked(MixerChannel ch, bool locked) {
    final keys = _muteLockKeys(ch);
    final locks = PrefsService.instance.muteLocks(mixerScope);
    return PrefsService.instance.setMuteLocks(
      mixerScope,
      locked ? locks.union(keys) : locks.difference(keys),
    );
  }

  /// Does nothing while the mute is locked. Mute groups and scenes still work.
  void toggleMute(MixerChannel ch, {bool Function()? guard}) {
    if (muteLocked(ch)) return;
    if (ch.master) {
      store.setMasterMuted(!store.masterMutedNote.value);
    } else {
      // Read the live notifier, not the snapshot: the page no longer
      // rebuilds on mute taps so ch.muted may be stale.
      final live = ch.channel != null
          ? store.muteOf(ch.channel!).value
          : ch.muted;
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
        (!scope.editable ||
            scope.gainMatch.isNotEmpty ||
            scope.gain == null ||
            scope.gain != ch.params['gain'])) {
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
    if (range == null || !value.isFinite || gainContextOf(ch) != expected) {
      return;
    }
    final step = gainStepOf(ch);
    if (store.gainPresentationFor(ch.channel!)?['step'] != null &&
        step == null) {
      return;
    }
    focusReadout(ch, MixerReadoutControl.gain);
    store.openChannel(ch.channel!);
    if (store.stripKey != ch.key || gainContextOf(ch) != expected) return;
    store.cmdParam(
      'gain',
      step?.snap(value) ?? value.clamp(range.first, range.last),
    );
  }

  /// Show a page. Only the choice is saved; nothing is sent to the mixer.
  Future<void> openPage(String key) async {
    if (edit.holding) return;
    endSpill();
    if (!pages.any((page) => page.key == key)) return;
    // A page that is gone can still be the saved choice.
    final saved = PrefsService.instance.mixerSelection(mixerScope);
    if (key == selectionKey && (saved == null || saved == key)) return;
    // Choose first: the bank notifies listeners that read the selection.
    final saving = _rememberSelection(key);
    if (!key.startsWith(_layerSelectionPrefix)) store.setBank(key);
    if (edit.active) {
      _selectedKey = _effectiveStrips.firstOrNull?.key;
      notifyListeners();
    } else {
      _selectFirst();
    }
    await saving;
  }

  /// The key of a page: from another page of the app it also brings the mixer
  /// back when that page is already the chosen one.
  void tapPage(String key) {
    final again = !edit.holding && key == selectionKey;
    unawaited(openPage(key));
    if (again) onShowMixer?.call();
  }

  List<String> _pageKeys(MixerLayer page) =>
      page.followsBank
          ? store.bankKeys(page.id)
          : page.keysFor(store.musicianEndpoint);

  /// The channels with a meter that [goTo] can show, in the mixer's order.
  List<MixerChannel> get meterLanes {
    final paged = {for (final entry in pages) ..._pageKeys(entry.page)};
    final strips = {for (final strip in store.engine.strips) strip.ch: strip};
    return [
      for (final group in store.groups)
        for (final ladder in group.ladders)
          if (strips[ladder.ch] case final strip?
              when paged.contains(strip.key) &&
                  store.engine.hasMeter(strip.ch) &&
                  store.accessTargetAllowed(strip.key))
            _channel(strip),
    ];
  }

  /// Select a channel and bring its strip into view, on the page with all
  /// channels when this one is without it.
  void goTo(int channel, {bool following = false}) {
    if (edit.active) return;
    final strip = store.engine.strips.where((s) => s.ch == channel).firstOrNull;
    if (strip == null ||
        !following && !store.accessTargetAllowed(strip.key) ||
        // It has no strip on any page of this mix.
        store.sendsOnFaders &&
            store.engine.hasConnector(strip.ch) &&
            !store.isMixerStripVisible(strip)) {
      return;
    }
    bool shown() => _viewMembers.any((s) => s.key == strip.key);
    if (!shown()) {
      final having = pages.where((e) => _pageKeys(e.page).contains(strip.key));
      final page =
          having.where((e) => e.key == 'view:all').firstOrNull ??
          having.firstOrNull;
      if (page == null) return;
      unawaited(openPage(page.key));
      if (!shown()) return;
    }
    select(_channel(strip));
    _followRevision++;
    revealPending = true;
    _notifySelection();
  }

  void _selectFirst() {
    final first = channels.firstOrNull;
    if (first != null) select(first);
    notifyListeners();
  }

  /// Channel-page swipes follow the complete bank/layer, across mixer pages,
  /// without jumping to the master or a different strip family.
  void moveProcessingSelection(int delta) {
    if (delta == 0 || store.outputProcessingTarget != null) return;
    if (choice.settingsOpen) return choice.stepSettings(delta);
    final family = store.stripKey.split('/').first;
    final siblings = _processingMembers
        .where((s) => s.key.split('/').first == family)
        .toList();
    final current = siblings.indexWhere((s) => s.key == store.stripKey);
    final next = current + delta.sign;
    if (current < 0 || next < 0 || next >= siblings.length) return;
    final target = siblings[next];
    final index = _memberPageIndex(target);
    if (index < 0) return;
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
        stepped(MixerFaderScale.fromEngine(live), delta),
        scope: faderScope(ch),
      );
    }
  }

  @override
  void dispose() {
    _disposed = true;
    edit._clear();
    midi.dispose();
    choice.dispose();
    store.removeListener(_changed);
    PrefsService.instance.removeListener(_layersChanged);
    if (_gainOnFaders) store.setGainFadersActive(false);
    gainInHand.dispose();
    readoutFocus.dispose();
    faderTouchActive.dispose();
    super.dispose();
  }
}

/// What the readout shows. With the gains on the faders, the control of a
/// strip is its gain.
class _ReadoutFocus extends ValueNotifier<MixerReadoutFocus> {
  final MixerController _mixer;
  _ReadoutFocus(this._mixer) : super(MixerController._noFocus);

  @override
  set value(MixerReadoutFocus next) {
    final key = next.key ?? _mixer._selectedKey;
    super.value =
        _mixer.gainOnFaders &&
            key != 'master' &&
            next.control == MixerReadoutControl.volume
        ? (key: next.key, control: MixerReadoutControl.gain)
        : next;
  }
}

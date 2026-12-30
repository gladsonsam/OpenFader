// Channel screen: preamp, EQ, dynamics, sends, groups, and source tabs.
// The owner implements the store over the engine. Freshness comes from the
// single shell-owned 80 ms loop; this page owns no timer.

import '../core/plain_error.dart';
import '../core/channel_name.dart';
import '../core/destination_controls.dart';
import '../widgets/group_channels.dart';
import '../widgets/key_listen.dart';
import '../core/processor_presets.dart';
import '../core/steps.dart';

import 'dart:async';
import 'dart:convert' show jsonEncode, utf8;
import 'dart:math' as math;

import 'package:flutter/foundation.dart' show ValueListenable, listEquals;
import 'package:material_ui/material_ui.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/semantics.dart' show CustomSemanticsAction;

import '../core/channel_views.dart';
import '../core/control_reset.dart';
import '../core/audio_spectrum_peaks.dart';
import '../engine.dart' show AudioSpectrumFrame;
import '../core/feedback_eq.dart';
import '../core/gain_compensation.dart';
import '../settings/prefs.dart';
import '../mixer/geometry.dart';
import '../widgets/channel/graph_axis.dart';
import '../widgets/channel/graph_node.dart';
import '../widgets/channel/eq_shape_glyph.dart';
import '../ui/console.dart';
import '../u4law.dart';

import '../widgets/channel_widgets.dart';
import '../widgets/channel/eq_line.dart';
import '../widgets/processor_preset_library.dart';
import '../widgets/destination_control_editor.dart';

part 'processing_input.dart';
part 'processing_gain_review.dart';
part 'channel_controls.dart';
part 'processing_assignments.dart';
part 'processing_eq.dart';
part 'processing_eq_tile.dart';
part 'processing_eq_source.dart';
part 'processing_workspace.dart';
part 'processing_dynamics.dart';
part 'processing_mobile.dart';
part 'processing_plugins.dart';

// Channel tabs: sends lives inside Input; presets is a per-processor dropdown.
enum ChannelTab { input, gate, comp, eq }

typedef SpectrumSelection = ({int epoch, String position, List<String> choices});

/// Only a measured source from the owner's current lease can open a picker.
/// A paused priority lease can still be switched off.
typedef SpectrumSourceView = ({
  int request,
  int epoch,
  int access,
  int base,
  int? pinned,
  int? actual,
  bool? priority,
});
typedef SpectrumSourceOption = ({int ch, String key, String label, String name});

/// A value on its way to the mixer, with the range it was set in.
typedef SentParam = ({double value, Map<String, dynamic>? metadata});

// Implemented by the shell over the engine or a fixture sim.
abstract class ChannelStore extends ChangeNotifier
    implements ChannelNameStore, ProcessorPresetStore, KeyListenStore {
  String get stripKey;
  int get connectionEpoch;
  // A removed local limit must not revive a previously captured editor.
  int get controlAccessEpoch => 0;
  String get displayName;

  String get channelNumber;

  /// Live fader notifier for the toolbar readout + typed entry.
  ValueNotifier<double> faderNote();

  /// Captures the current strip fader independently of the active monitor mix.
  /// A missing identity disables numeric entry.
  Object? get channelFaderIdentity => null;

  /// Typed dB bounds supported by the provider and current UI conversion.
  List<double>? get faderEntryRange => null;

  /// Move this channel's fader to an absolute dB value.
  void setFaderDb(double db);

  // --- param plane (echo-confirmed reads, caps gating) ---
  double? paramNum(String leaf);
  bool? paramBool(String leaf);

  /// What was sent once, until the mixer answers or does not in time.
  SentParam? sentParam(String leaf) => null;
  bool supports(String leaf);
  String? localAccessMessage(String leaf) => null;

  // Catalogue reads do not imply a hydrated or editable live value.
  bool get capabilitiesReady;
  Map<String, dynamic>? paramMetadata(String leaf);
  bool paramApplies(String leaf) => paramMetadata(leaf) != null;

  // --- commands ---
  void cmdParam(String leaf, Object value);
  void cmdFocus();
  void cmdLock();
  void cmdUnlock();

  // --- live feeds (80 ms loop target) ---
  ValueNotifier<double> get levelDb;

  /// [levelDb] where the mixer reads it after the preamp and before the fader,
  /// so that it answers to the gain. Else null.
  ValueListenable<double>? get inputLevelDb => null;
  ValueNotifier<List<double>> get spectrum;
  ValueListenable<AudioSpectrumFrame?> get audioSpectrum =>
      const AlwaysStoppedAnimation<AudioSpectrumFrame?>(null);
  FeedbackEqStore? get feedbackEq => null;
  GainCompensationStore? get gainCompensation => null;

  ValueListenable<AudioSpectrumPeaks> get audioSpectrumPeaks =>
      const AlwaysStoppedAnimation<AudioSpectrumPeaks>(
        AudioSpectrumPeaks.empty(),
      );

  void resetAudioSpectrumPeaks() {}

  /// One of [AudioSpectrumPeaks.holdSeconds]. Applies on this device only.
  int get spectrumPeakHold => AudioSpectrumPeaks.untilReset;
  Future<void> setSpectrumPeakHold(int seconds) async {}
  bool get canTargetSpectrum => false;
  void setChannelSpectrumActive(bool active, {Object? owner}) {}
  SpectrumSelection? get spectrumSelection => null;
  SpectrumSourceView? spectrumSource(Object owner) => null;
  List<SpectrumSourceOption> spectrumSourceOptions(SpectrumSourceView view,
          {required Object owner}) => const [];
  void setSpectrumSource(SpectrumSourceView view,
      {required Object owner, SpectrumSourceOption? pin, bool? priority}) {}
  bool get spectrumMatchesEq => true;
  String? get spectrumNotice => null;
  int? spectrumResumeToken(Object owner) => null;
  void resumeSpectrum(int token, {required Object owner}) {}
  void setSpectrumPosition(SpectrumSelection current, String position,
      {required Object owner}) {}
  bool get hasDynamicsMeters => false;
  /// Whether the mixer measures its gates too.
  bool get hasGateMeters => true;
  /// Whether the mixer measures this channel at all.
  bool get hasLevelMeter => true;
  String? get dynamicsMetersUnavailableReason => null;
  ValueListenable<ChannelDynamicsMetersVm?> get dynamicsMeters =>
      const AlwaysStoppedAnimation<ChannelDynamicsMetersVm?>(null);
  ValueListenable<double?> get automixGain =>
      const AlwaysStoppedAnimation<double?>(null);
  AutomixGainState get automixGainState => AutomixGainState.unavailable;
  Listenable get reductionChanges => levelDb;
  double? grDb(DynKind kind);
  Future<void> pollMeters();

  // --- snapshots ---
  ChannelPreampVm get preamp;
  ChannelPreampScopeVm? get preampScope => null;
  void matchPreampGain(ChannelPreampScopeVm reviewed, double value);
  Object? inputStageContext(String leaf) => null;
  ({Object context, bool paired})? linkedEditContext(String leaf) => null;
  Object? sendGestureContext(int slot) => null;

  /// Null means unknown or not a source-dependent provider.
  bool? get preampGainAvailable => null;
  bool? get preampPhantomAvailable => null;

  /// Provider text for 48V that the current source does not have.
  String? get preampPhantomReason => null;
  List<double>? get preampGainRange => null;
  bool get hasDelay => false;
  ChannelDelayVm? get delay => null;
  void setDelay(ChannelDelayVm snapshot, double value) {}
  ChannelSourceVm get source;
  ChannelInputSourceVm? get inputSource => null;
  List<ChannelInputSourceVm> get inputSourcePatches =>
      inputSource == null ? const [] : [inputSource!];
  void setInputSource(
    ChannelInputSourceVm snapshot,
    ChannelInputSourceChoice choice,
  ) {}
  ChannelSourceModeVm? get sourceMode => null;
  void setSourceMode(ChannelSourceModeVm snapshot, int mode) {}
  ChannelSourceSettingsVm? get sourceSettings => null;
  void setSourceName(ChannelSourceSettingsVm snapshot, String name) {}
  void setSourceColor(ChannelSourceSettingsVm snapshot, double color) {}
  void setSourceMuted(ChannelSourceSettingsVm snapshot, bool muted) {}
  void setSourceSelected(int selected);
  void setSendPan(int slot, double pan);

  // Stable per-channel feed for `level` or `pan`. Null means no value arrived.
  ValueNotifier<double?> sendParamNote(int slot, String param);
  bool? get mainAssigned;
  void setMainAssigned(bool on);
  /// The assignment that puts a channel in the open strip, where that is a
  /// DCA.
  String? get groupAssignment => null;
  int get dcaCount;
  bool? dcaAssigned(int group);
  String dcaGroupLabel(int group) => 'VCA ${group + 1}';

  List<DestinationControlVm> get rtaSettings => const [];
  List<DestinationControlVm> get inputInserts => const [];
  List<DestinationControlVm> get automixSettings => const [];

  /// Turns on the automix group that this channel is in.
  ({String label, DestinationControlVm control})? get automixSwitch => null;
  ChannelEqVm get eq;

  /// Fires when the frequency, gain or Q of a band moves. Everything else
  /// about the EQ arrives with the store itself.
  ValueListenable<int> get eqChanges;

  /// Counts those moves for one band; 0 is the high-pass filter.
  int eqBandRevision(int band);

  /// Fires when a gate, compressor or preamp value of this channel moves while
  /// a page shows it. The store itself follows once the value rests.
  Listenable get valueChanges;

  /// The same for one parameter.
  Listenable valueChangesOf(String leaf);
  ChannelDynVm get gate;
  ChannelDynVm get comp;
  List<ChannelSendVm> get sends;
  @override
  bool destinationControlIsCurrent(DestinationControlVm control) => false;
  Future<String?> setDestinationControl(
    DestinationControlVm control,
    double value,
  ) async => 'This is not available now.';
  int get subgroupCount;
  int get muteGroupCount;
  String muteGroupLabel(int g);
  bool? subgroupAssigned(int g);
  bool? muteGroupAssigned(int g);
  bool get locked;

  /// What the lock offers now, or null while another device keeps it.
  String? get lockAction;
  bool get focused;

  // --- tab + selection state ---
  ChannelTab get tab;
  void setTab(ChannelTab tab);
  void selectEqBand(int band);

  // --- edits ---
  EqGesture? beginEqGesture(EqBandVm band) => null;
  void setEqParam(int band, String param, double value);

  void setEqBandType(int band, int value);
  void setEqOn(bool on);

  /// An EQ may have no switch, and is always on then.
  bool get hasEq;
  void setEqBandOn(int band, bool on);

  void setDynParam(DynKind kind, String prop, double value);
  void setDynOn(DynKind kind, bool on);
  void setSendLevel(int slot, double value);
  void setSendTap(int slot, int tap);
  void setSendMute(int slot, bool muted);
  void togglePhantom();
  void toggleInvert();
  void setPreamp(String leaf, double value);
}

// One focused numeric control: tapping the top readout opens typed entry.
class ChannelFocus {
  final String title;
  final String label;

  /// What the bar calls the control, and the same for a narrow place. Without
  /// them it is the title with the label, or the label alone.
  final String? fullLabel, compactLabel;
  /// False when the control no longer describes the selected signal path.
  final bool Function()? matchesTarget;
  final String Function() text;
  final String Function()? entryText;
  final Listenable? valueListenable;
  /// An idle readout follows the desk. A typed entry belongs to the exact
  /// setting and participants the operator saw when opening the editor.
  final Object? Function()? editIdentity;

  /// The value that shows as -∞, for a control that has one.
  final double? silence;
  final double _min;
  final double _max;
  final List<double>? Function()? resolveRange;

  /// Maps a typed number to its exact provider step, or rejects it.
  final double? Function(double)? resolveChoice;
  final String choiceError;
  bool get enabled => resolveRange == null || resolveRange!() != null;
  double get min => resolveRange?.call()?.first ?? _min;
  double get max => resolveRange?.call()?.last ?? _max;
  final ValueChanged<double> apply;

  /// Opens the value for typing as soon as it is shown.
  final bool typing;

  /// This control with its value open for typing.
  ChannelFocus get forTyping => ChannelFocus(
    title: title,
    label: label,
    fullLabel: fullLabel,
    compactLabel: compactLabel,
    matchesTarget: matchesTarget,
    text: text,
    entryText: entryText,
    valueListenable: valueListenable,
    editIdentity: editIdentity,
    silence: silence,
    min: _min,
    max: _max,
    resolveRange: resolveRange,
    resolveChoice: resolveChoice,
    choiceError: choiceError,
    apply: apply,
    typing: true,
  );

  const ChannelFocus({
    this.typing = false,
    required this.title,
    required this.label,
    this.fullLabel,
    this.compactLabel,
    this.matchesTarget,
    required this.text,
    this.entryText,
    this.valueListenable,
    this.editIdentity,
    this.silence,
    required this._min,
    required this._max,
    this.resolveRange,
    this.resolveChoice,
    this.choiceError = 'Choose a listed value',
    required this.apply,
  });
}

class ChannelPage extends StatefulWidget {
  final String stripKey;
  final ChannelStore store;

  /// Shell-owned mixer widgets preserve the actual strip/bank state. The
  /// processing page only places them; it never creates a second mixer store.
  final Widget? mixerControls;
  final ValueNotifier<ChannelFocus?>? controlFocus;

  /// The page has its own menu and [mixerControls] a sidebar. Without them a
  /// [ChannelTabMenu] stands beside the page.
  final bool rail;

  /// Positive steps select the next channel in the shell's bank/layer order.
  final ValueChanged<int>? onChannelStep;

  /// All strips by kind, in the order of the mixer.
  final List<NamedStrips> Function()? strips;

  /// Opens the plugins on the recorder track of this channel. Null hides them.
  final VoidCallback? onPlugins;

  const ChannelPage({
    super.key,
    required this.stripKey,
    required this.store,
    this.mixerControls,
    this.rail = true,
    this.controlFocus,
    this.onChannelStep,
    this.strips,
    this.onPlugins,
  });

  @override
  State<ChannelPage> createState() => _ChannelPageState();
}

class _ChannelPageState extends State<ChannelPage> {
  final _swipePointers = <int>{};
  bool _swipeMultiTouch = false;
  double _swipeDistance = 0;
  ChannelTab? _swipeTab;
  String? _swipeStripKey;
  int? _swipeEpoch;
  String? _stepStripKey;
  int? _stepEpoch;
  VelocityTracker? _swipeVelocity;
  Offset _swipeOrigin = Offset.zero;
  bool _scrollGesture = false;
  int _swipeSequence = 0;
  final _contentScroll = ScrollController();

  /// Counts the processors opened by a swipe. Each of them starts at its top.
  int _swipedPages = 0;

  /// This drag has already opened the next channel.
  bool _stepped = false;
  double _edgeSwipeDistance = 0;
  bool _scrollStartedAtTop = false, _scrollStartedAtBottom = false;

  late final _focus = widget.controlFocus ?? ValueNotifier<ChannelFocus?>(null);

  @override
  void initState() {
    super.initState();
    widget.store.cmdFocus();
  }

  @override
  void didUpdateWidget(covariant ChannelPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.stripKey != widget.stripKey) {
      if (_swipeTab != null) {
        _swipeTab = null;
        _swipeMultiTouch = true;
      }
      _focus.value = null;
      widget.store.cmdFocus();
    }
  }

  @override
  void dispose() {
    _contentScroll.dispose();
    if (widget.controlFocus == null) _focus.dispose();
    super.dispose();
  }

  void _switchTab(ChannelStore store, ChannelTab tab) {
    if (tab == store.tab) return;
    _stopContentScroll();
    _openTab(store, _focus, tab);
  }

  ChannelTab _navigationTab(ChannelStore store) =>
      _availableTabs(store).contains(store.tab) ? store.tab : ChannelTab.input;

  void _stopContentScroll() {
    if (_contentScroll.hasClients) {
      // Do not carry a flick's ballistic scroll into the newly selected page.
      _contentScroll.jumpTo(_contentScroll.offset);
    }
  }

  static bool _flick(double distance, double velocity) =>
      distance.abs() >= AppDesign.pageFlingDistance &&
      velocity.abs() >= AppDesign.pageFlingVelocity &&
      velocity.sign == distance.sign;

  /// Swipe up at the end of a page for the next processor, down at its start
  /// for the one before. The first and the last do not wrap.
  void _finishSwipe(ChannelStore store, double distance, double velocity) {
    if (!mounted) return;
    final start = _swipeTab;
    _swipeTab = null;
    _edgeSwipeDistance = 0;
    if (_swipeMultiTouch ||
        start == null ||
        _navigationTab(store) != start ||
        store.stripKey != _swipeStripKey ||
        store.connectionEpoch != _swipeEpoch ||
        distance.abs() < AppDesign.pageSwipeDistance &&
            !_flick(distance, velocity)) {
      return;
    }
    final tabs = _availableTabs(store);
    final index = tabs.indexOf(start);
    if (index < 0) return;
    final next = index + (distance < 0 ? 1 : -1);
    if (next < 0 || next >= tabs.length) return;
    _swipedPages++;
    _switchTab(store, tabs[next]);
  }

  void _startStep(ChannelStore store) {
    _swipeDistance = 0;
    _stepped = false;
    _stepStripKey = store.stripKey;
    _stepEpoch = store.connectionEpoch;
  }

  /// The next channel opens as soon as the finger has gone far enough, once in
  /// a drag.
  void _dragStep(ChannelStore store, double delta) {
    _swipeDistance += delta;
    if (_swipeDistance.abs() >= AppDesign.pageSwipeDistance) _step(store);
  }

  void _endStep(ChannelStore store, double velocity) {
    if (_flick(_swipeDistance, velocity)) _step(store);
  }

  void _step(ChannelStore store) {
    if (_stepped ||
        _swipePointers.length > 1 ||
        store.stripKey != _stepStripKey ||
        store.connectionEpoch != _stepEpoch) {
      return;
    }
    _stepped = true;
    _stopContentScroll();
    widget.onChannelStep?.call(_swipeDistance < 0 ? 1 : -1);
  }

  /// A page that is longer by no more than its margin has nothing to scroll to.
  static const _scrollRest = AppDesign.spaceMd;

  bool _trackScrollEdge(ScrollNotification notification) {
    if (notification.depth != 0 || notification.metrics.axis != Axis.vertical) {
      return false;
    }
    if (notification is ScrollStartNotification &&
        notification.dragDetails != null) {
      _scrollStartedAtTop = notification.metrics.extentBefore <= _scrollRest;
      _scrollStartedAtBottom = notification.metrics.extentAfter <= _scrollRest;
      _edgeSwipeDistance = 0;
    }
    final details = switch (notification) {
      OverscrollNotification() => notification.dragDetails,
      ScrollUpdateNotification() => notification.dragDetails,
      _ => null,
    };
    if (details == null || _swipeMultiTouch || _swipeTab == null) return false;
    _scrollGesture = true;
    final delta = details.delta.dy;
    // Only a drag that starts where there is nothing more to scroll turns the
    // page. One that ends there has only scrolled.
    final outward =
        (_scrollStartedAtTop &&
            notification.metrics.extentBefore <= _scrollRest &&
            delta > 0) ||
        (_scrollStartedAtBottom &&
            notification.metrics.extentAfter <= _scrollRest &&
            delta < 0);
    _edgeSwipeDistance = outward ? _edgeSwipeDistance + delta : 0;
    return false;
  }

  void _startSwipePointer(ChannelStore store, PointerEvent event) {
    if (!mounted) return;
    if (_swipePointers.isEmpty) {
      _swipeMultiTouch = false;
      _swipeSequence++;
      _swipeOrigin = event.position;
      _scrollGesture = false;
      _swipeTab = _navigationTab(store);
      _swipeStripKey = store.stripKey;
      _swipeEpoch = store.connectionEpoch;
      _edgeSwipeDistance = 0;
      _scrollStartedAtTop = false;
      _scrollStartedAtBottom = false;
      _swipeVelocity = VelocityTracker.withKind(event.kind)
        ..addPosition(event.timeStamp, event.position);
    }
    _swipePointers.add(event.pointer);
    if (_swipePointers.length > 1) {
      _swipeMultiTouch = true;
    }
  }

  void _endSwipePointer(
    ChannelStore store,
    PointerEvent event, {
    bool trackPosition = true,
  }) {
    if (trackPosition) {
      _swipeVelocity?.addPosition(event.timeStamp, event.position);
    }
    final travel = event.position - _swipeOrigin;
    final distance = _edgeSwipeDistance;
    final velocity = _swipeVelocity?.getVelocity().pixelsPerSecond.dy ?? 0;
    final sequence = _swipeSequence;
    final scroll = _scrollGesture && travel.dy.abs() > travel.dx.abs();
    _swipePointers.remove(event.pointer);
    // Let child recognizers finish their edit or scroll before replacing a
    // page. Never complete an old gesture after a newer pointer has started.
    scheduleMicrotask(() {
      if (!mounted || sequence != _swipeSequence || _swipePointers.isNotEmpty) {
        return;
      }
      if (scroll) {
        _finishSwipe(store, distance, velocity);
      } else {
        _swipeTab = null;
      }
    });
  }

  /// A sideways swipe on the strip opens the next or the previous channel. The
  /// fader and the pan of the strip keep their own drags.
  Widget _stripSwipe(ChannelStore store) {
    final step = widget.onChannelStep;
    if (step == null) return widget.mixerControls ?? const SizedBox.shrink();
    return Semantics(
      container: true,
      explicitChildNodes: true,
      label: 'Channel strip',
      customSemanticsActions: {
        const CustomSemanticsAction(label: 'Next channel'): () => step(1),
        const CustomSemanticsAction(label: 'Previous channel'): () => step(-1),
      },
      child: GestureDetector(
        dragStartBehavior: DragStartBehavior.down,
        onHorizontalDragStart: (_) => _startStep(store),
        onHorizontalDragUpdate: (details) => _dragStep(store, details.delta.dx),
        onHorizontalDragEnd: (details) =>
            _endStep(store, details.primaryVelocity ?? 0),
        child: widget.mixerControls,
      ),
    );
  }

  Widget _swipeNavigation(ChannelStore store, Widget child) {
    return Listener(
      onPointerDown: (event) => _startSwipePointer(store, event),
      onPointerMove: (event) =>
          _swipeVelocity?.addPosition(event.timeStamp, event.position),
      onPointerUp: (event) => _endSwipePointer(store, event),
      onPointerPanZoomStart: (event) => _startSwipePointer(store, event),
      onPointerPanZoomUpdate: (event) => _swipeVelocity?.addPosition(
        event.timeStamp,
        event.position + event.pan,
      ),
      onPointerPanZoomEnd: (event) =>
          _endSwipePointer(store, event, trackPosition: false),
      onPointerCancel: (event) {
        if (!mounted) return;
        _swipePointers.remove(event.pointer);
        _swipeMultiTouch = true;
        _swipeTab = null;
      },
      child: NotificationListener<ScrollNotification>(
        onNotification: _trackScrollEdge,
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          dragStartBehavior: DragStartBehavior.down,
          // Graph/slider recognizers retain their edits. Scroll views consume
          // vertical drags while they have content in that direction.
          onHorizontalDragStart: (_) => _startStep(store),
          onHorizontalDragUpdate: (details) =>
              _dragStep(store, details.delta.dx),
          onHorizontalDragEnd: (details) =>
              _endStep(store, details.primaryVelocity ?? 0),
          onVerticalDragStart: (_) => _swipeDistance = 0,
          onVerticalDragUpdate: (details) => _swipeDistance += details.delta.dy,
          onVerticalDragEnd: (details) => _finishSwipe(
            store,
            _swipeDistance,
            details.primaryVelocity ?? 0,
          ),
          child: child,
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      resizeToAvoidBottomInset: false,
      backgroundColor: ConsolePalette.of(context).page,
      body: SafeArea(
        child: ListenableBuilder(
          listenable: Listenable.merge([widget.store, PrefsService.instance]),
          builder: (context, _) {
            final store = widget.store;
            final size = MediaQuery.sizeOf(context);
            final wide =
                size.width >= AppDesign.phoneBreakpoint ||
                AppDesign.landscapePhone(size);
            final selectedTab = _navigationTab(store);
            final tabbed = _availableTabs(store).length > 1;
            final content = ValueEntry(
              type: () => _focus.value = _focus.value?.forTyping,
              child: StripProcessorPanel(
                besideStrip: true,
                store: store,
                strips: widget.strips,
                selectedTab: selectedTab,
                scrollController: _contentScroll,
                scrollPage: _swipedPages,
                onFocus: (focus) => _focus.value = focus,
              ),
            );
            return LayoutBuilder(
              builder: (context, bounds) {
                final stripWidth = !widget.rail
                    ? MixerGeometry.stripWidth(bounds.maxWidth, false, 8, 0)
                    : wide
                    ? MixerGeometry.stripWidth(bounds.maxWidth, false) +
                          MixerGeometry.mixerRailWidth(bounds.maxWidth)
                    : bounds.maxWidth * 104 / 466;
                return Row(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    Expanded(
                      child: _swipeNavigation(
                        store,
                        Row(
                          crossAxisAlignment: CrossAxisAlignment.stretch,
                          children: [
                            if (wide && tabbed && widget.rail)
                              Padding(
                                padding: const EdgeInsets.fromLTRB(
                                  AppDesign.spaceMd,
                                  AppDesign.spaceMd,
                                  0,
                                  AppDesign.spaceMd,
                                ),
                                child: SizedBox(
                                  width: (bounds.maxWidth * 178 / 1823).clamp(
                                    128.0,
                                    178.0,
                                  ),
                                  child: _SideMenu(
                                    store: store,
                                    tab: selectedTab,
                                    onTab: (t) => _switchTab(store, t),
                                    onPlugins: widget.onPlugins,
                                  ),
                                ),
                              ),
                            Expanded(
                              child: Column(
                                children: [
                                  Expanded(
                                    child: content,
                                  ),
                                  if (!wide && tabbed)
                                    _BottomNav(
                                      store: store,
                                      tab: selectedTab,
                                      onTab: (t) => _switchTab(store, t),
                                      onPlugins: widget.onPlugins,
                                    ),
                                ],
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                    SizedBox(width: stripWidth, child: _stripSwipe(store)),
                  ],
                );
              },
            );
          },
        ),
      ),
    );
  }
}

/// Input and output processing use the same native parameter presentations.
/// The parent chooses the tab without changing the state of the processor.
class StripProcessorPanel extends StatelessWidget {
  final ChannelStore store;
  final ChannelTab selectedTab;
  final ValueChanged<ChannelFocus> onFocus;
  final ScrollController? scrollController;

  /// Another number starts at the top again.
  final int scrollPage;
  final bool besideStrip;

  /// More for the menu of the equalizer.
  final List<ConsoleMoreAction> eqMore;

  /// As in [ChannelPage].
  final List<NamedStrips> Function()? strips;

  /// Under the part of the strip, which leaves it this height.
  final Widget? after;
  final double afterHeight;

  /// Whether the input part has sends or groups of this strip.
  static bool hasRoutes(ChannelStore store) =>
      _InputGroups.exists(store) || store.sends.isNotEmpty;

  const StripProcessorPanel({
    super.key,
    this.after,
    this.afterHeight = 0,
    this.eqMore = const [],
    this.besideStrip = false,
    this.strips,
    required this.store,
    required this.selectedTab,
    required this.onFocus,
    this.scrollController,
    this.scrollPage = 0,
  });

  @override
  Widget build(BuildContext context) => besideStrip
      ? _page(onFocus)
      // The page of a channel offers typing itself.
      : _TypedValues(onFocus: onFocus, builder: _page);

  Widget _page(ValueChanged<ChannelFocus> onFocus) {
    Widget tabContent(double height) => switch (selectedTab) {
      ChannelTab.input => _InputTab(
        store: store,
        onFocus: onFocus,
        strips: strips,
        height: height - AppDesign.spaceMd * (besideStrip ? 2 : 1),
      ),
      ChannelTab.eq => _EqTab(store: store, onFocus: onFocus, more: eqMore),
      ChannelTab.gate =>
        _DynTab(store: store, onFocus: onFocus, kind: DynKind.gate),
      ChannelTab.comp =>
        _DynTab(store: store, onFocus: onFocus, kind: DynKind.comp),
    };
    return LayoutBuilder(
      builder: (context, viewport) => SingleChildScrollView(
        controller: scrollController,
        // The processors share their frame and scroll position.
        key: PageStorageKey((
          selectedTab == ChannelTab.input
              ? 'processing-input'
              : 'processing-frame',
          scrollPage,
        )),
        child: ConstrainedBox(
          constraints: BoxConstraints(minHeight: viewport.maxHeight),
          child: KeyedSubtree(
            key: ValueKey((store.connectionEpoch, store.stripKey, selectedTab)),
            child: Padding(
              padding: EdgeInsets.fromLTRB(
                AppDesign.spaceMd,
                // Under the surface that chooses the output, which has the gap.
                besideStrip ? AppDesign.spaceMd : 0,
                // A strip has the rest of the space in its own lane.
                AppDesign.spaceMd - (besideStrip ? AppDesign.spaceXs : 0),
                AppDesign.spaceMd,
              ),
              child: switch (after) {
                null => tabContent(viewport.maxHeight),
                final after => Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  spacing: AppDesign.spaceMd,
                  children: [
                    tabContent(
                      viewport.maxHeight - AppDesign.spaceMd - afterHeight,
                    ),
                    after,
                  ],
                ),
              },
            ),
          ),
        ),
      ),
    );
  }
}

/// Opens the value touched last for typing.
class _TypedValues extends StatefulWidget {
  final ValueChanged<ChannelFocus> onFocus;
  final Widget Function(ValueChanged<ChannelFocus> onFocus) builder;
  const _TypedValues({required this.onFocus, required this.builder});

  @override
  State<_TypedValues> createState() => _TypedValuesState();
}

class _TypedValuesState extends State<_TypedValues> {
  ChannelFocus? _last;

  @override
  Widget build(BuildContext context) => ValueEntry(
    type: () {
      if (_last case final focus?) widget.onFocus(focus.forTyping);
    },
    child: widget.builder((focus) => widget.onFocus(_last = focus)),
  );
}

List<ChannelTab> _availableTabs(ChannelStore store) => [
  for (final tab in ChannelTab.values)
    if (switch (tab) {
      ChannelTab.input => true,
      ChannelTab.gate => store.paramApplies('gate_on'),
      ChannelTab.comp => store.paramApplies('comp_on'),
      ChannelTab.eq => store.hasEq,
    })
      tab,
];

const _tabLabels = {
  ChannelTab.input: 'Input',
  ChannelTab.gate: 'Gate',
  ChannelTab.comp: 'Comp',
  ChannelTab.eq: 'EQ',
};

bool? _tabStatus(ChannelStore store, ChannelTab tab) => switch (tab) {
      ChannelTab.input => null,
      ChannelTab.gate => store.paramBool('gate_on'),
      ChannelTab.comp => store.paramBool('comp_on'),
      ChannelTab.eq => store.paramBool('eq_on'),
    };

bool _tabOff(ChannelStore store, ChannelTab tab) => switch (tab) {
  ChannelTab.input => false,
  ChannelTab.gate => !store.gate.on,
  ChannelTab.comp => !store.comp.on,
  ChannelTab.eq => !store.eq.on,
};

void _openTab(
  ChannelStore store,
  ValueNotifier<ChannelFocus?> focus,
  ChannelTab tab,
) {
  store.setTab(tab);
  focus.value = tab == ChannelTab.eq
      ? eqFreqFocus(store, store.eq.selectedBand)
      : null;
}

/// The parts of a channel under the toolbar of a phone on its side.
class ChannelTabMenu extends StatelessWidget {
  final ChannelStore store;
  final ValueNotifier<ChannelFocus?> focus;
  const ChannelTabMenu({super.key, required this.store, required this.focus});

  /// What the menu needs under the toolbar.
  static double heightOf(BuildContext context, ChannelStore store) {
    final tabs = _availableTabs(store).length;
    return tabs < 2
        ? 0
        : tabs * (ConsoleSectionRow.heightOf(context) + 1) + AppDesign.spaceXs;
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: store,
    builder: (context, _) {
      final tabs = _availableTabs(store);
      if (tabs.length < 2) return const SizedBox.shrink();
      final open = tabs.contains(store.tab) ? store.tab : ChannelTab.input;
      return Padding(
        padding: const EdgeInsets.fromLTRB(
          AppDesign.spaceXs,
          0,
          AppDesign.spaceXs,
          AppDesign.spaceXs,
        ),
        child: ConsoleSections(
          children: [
            for (final tab in tabs)
              SizedBox(
                height: ConsoleSectionRow.heightOf(context),
                child: _MenuRow(
                  store: store,
                  tab: tab,
                  active: tab == open,
                  beside: true,
                  tight: true,
                  onTap: () {
                    if (tab != store.tab) _openTab(store, focus, tab);
                  },
                ),
              ),
          ],
        ),
      );
    },
  );
}

class _SideMenu extends StatelessWidget {
  final ChannelStore store;
  final ChannelTab tab;
  final ValueChanged<ChannelTab> onTab;
  final VoidCallback? onPlugins;
  const _SideMenu({
    required this.store,
    required this.tab,
    required this.onTab,
    this.onPlugins,
  });

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) {
      final tabs = _availableTabs(store);
      final text = MediaQuery.textScalerOf(context);
      // Every tab stays in sight where the page is short.
      final least = math.max(
        AppDesign.touchTarget,
        text.scale(AppDesign.controlLabel + AppDesign.smallLabel) * 1.3 +
            AppDesign.spaceSm * 2,
      );
      final stacked =
          text.scale(AppDesign.entryValue + AppDesign.smallLabel) * 1.3 +
          AppDesign.spaceMd * 2 +
          AppDesign.spaceSm +
          AppDesign.touchTarget;
      final height = math.max(
        least,
        math.min(
          190.0,
          (box.maxHeight -
                      (onPlugins == null
                          ? 0
                          : _PluginEntry.heightOf(context) +
                                AppDesign.spaceMd)) /
                  tabs.length -
              1,
        ),
      );
      return SingleChildScrollView(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          spacing: AppDesign.spaceMd,
          children: [
            ConsoleSections(
              children: [
                for (final t in tabs)
                  SizedBox(
                    height: height,
                    child: _MenuRow(
                      store: store,
                      tab: t,
                      active: t == tab,
                      beside: height < stacked,
                      onTap: () => onTab(t),
                    ),
                  ),
              ],
            ),
            if (onPlugins case final open?) _PluginEntry(onTap: open),
          ],
        ),
      );
    },
  );
}

class _MenuRow extends StatelessWidget {
  final ChannelStore store;
  final ChannelTab tab;
  final bool active;

  /// The picture stands beside the name instead of below it.
  final bool beside;

  /// As low as a key, without On and Off in words.
  final bool tight;
  final VoidCallback onTap;
  const _MenuRow({
    this.tight = false,
    required this.store,
    required this.tab,
    required this.active,
    required this.beside,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final off = _tabOff(store, tab);
    final status = _tabStatus(store, tab);
    final name = FittedBox(
      fit: BoxFit.scaleDown,
      alignment: Alignment.centerLeft,
      child: Text(
        _tabLabels[tab]!,
        maxLines: 1,
        style: AppDesign.type(
          beside ? AppDesign.controlLabel : AppDesign.entryValue,
          weight: FontWeight.w600,
          color: active
              ? palette.accent
              : off
              ? palette.mutedText
              : palette.textSecondary,
        ),
      ),
    );
    // Known a moment after the page opens.
    final state = Text(
      status == null ? '' : status ? 'On' : 'Off',
      style: AppDesign.type(
        AppDesign.smallLabel,
        weight: FontWeight.w600,
        color: palette.mutedText,
      ),
    );
    final picture = RepaintBoundary(
      child: Opacity(
        opacity: off ? palette.dimmed(.35) : 1,
        child: _NavPreview(store: store, tab: tab),
      ),
    );
    return Semantics(
      button: true,
      excludeSemantics: true,
      selected: active,
      label: '${_tabLabels[tab]} processing',
      value: status == null ? null : status ? 'On' : 'Off',
      onTap: onTap,
      child: ConsoleFocus(onTap: onTap, child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onTap: onTap,
        child: Container(
          color: active ? palette.selectionFill : null,
          padding: tight
              ? const EdgeInsets.symmetric(
                  horizontal: AppDesign.spaceSm,
                  vertical: AppDesign.spaceXs,
                )
              : beside
              ? const EdgeInsets.symmetric(
                  horizontal: AppDesign.spaceMd,
                  vertical: AppDesign.spaceSm,
                )
              : const EdgeInsets.all(AppDesign.spaceMd),
          child: beside
              ? Row(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  spacing: AppDesign.spaceXs,
                  children: [
                    Expanded(
                      child: Column(
                        mainAxisAlignment: MainAxisAlignment.center,
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [name, if (status != null && !tight) state],
                      ),
                    ),
                    SizedBox(
                      width: tight
                          ? AppDesign.controlLabel * 2
                          : AppDesign.touchTarget,
                      child: picture,
                    ),
                  ],
                )
              : Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    name,
                    state,
                    const SizedBox(height: AppDesign.spaceSm),
                    Expanded(child: picture),
                  ],
                ),
        ),
      ),),
    );
  }
}

double? _inputGainPosition(ChannelStore store) {
  if (!store.paramApplies('gain') || store.preampGainAvailable == false) {
    return null;
  }
  final gain = store.paramNum('gain');
  final metadata = store.paramMetadata('gain');
  final range = store.preampGainRange ?? parameterRange(metadata);
  if (gain == null ||
      !gain.isFinite ||
      metadata?['available'] == false ||
      range == null ||
      range.last <= range.first) {
    return null;
  }
  return ((gain - range.first) / (range.last - range.first)).clamp(0.0, 1.0);
}

bool? _inputPhantomReading(ChannelStore store) {
  if (!store.paramApplies('phantom')) return null;
  final scope = store.preampScope;
  // A linked preamp can report 48 V even when changes aren't allowed.
  if (scope != null) return scope.phantom;
  return store.preampPhantomAvailable == false ? null : store.paramBool('phantom');
}

class _NavPreview extends StatelessWidget {
  final ChannelStore store;
  final ChannelTab tab;
  const _NavPreview({required this.store, required this.tab});

  @override
  Widget build(BuildContext context) => tab == ChannelTab.eq
      ? _preview(context)
      : ListenableBuilder(
          listenable: store.valueChanges,
          builder: (context, _) => _preview(context),
        );

  Widget _preview(BuildContext context) {
    final palette = ConsolePalette.of(context);
    switch (tab) {
      case ChannelTab.input:
        final phantom = _inputPhantomReading(store);
        final fraction = _inputGainPosition(store);
        if (phantom == null && fraction == null) {
          return Center(
              child: Icon(Icons.input_outlined,
                  color: ConsolePalette.of(context).mutedText));
        }
        return Container(
          padding: const EdgeInsets.all(6),
          decoration: BoxDecoration(
            color: palette.panel,
            borderRadius: BorderRadius.circular(8),
          ),
          child: Column(
            mainAxisAlignment: MainAxisAlignment.center,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              if (fraction != null)
                Container(
                  height: 12,
                  decoration: BoxDecoration(
                    color: palette.chip,
                    borderRadius: BorderRadius.circular(3),
                    border: Border.all(color: palette.lineCtl, width: 1.5),
                  ),
                  child: FractionallySizedBox(
                    alignment: Alignment.centerLeft,
                    widthFactor: fraction.clamp(0.05, 1.0),
                    child: Container(
                      decoration: BoxDecoration(
                        color: palette.selectionFill,
                        border: Border.all(color: palette.accent),
                      ),
                    ),
                  ),
                ),
              if (phantom != null && fraction != null)
                const SizedBox(height: 4),
              if (phantom != null)
                Flexible(
                  child: FittedBox(
                    fit: BoxFit.scaleDown,
                    alignment: Alignment.centerRight,
                    child: Text(
                      '48V',
                      style: AppDesign.text(
                        family: AppDesign.font,
                        size: AppDesign.caption,
                        weight: FontWeight.w700,
                        color: phantom ? palette.phantom : palette.textSubtle,
                      ),
                    ),
                  ),
                ),
            ],
          ),
        );
      case ChannelTab.gate:
      case ChannelTab.comp:
        final kind = tab == ChannelTab.gate ? DynKind.gate : DynKind.comp;
        final dyn = kind == DynKind.gate ? store.gate : store.comp;
        final color = kind == DynKind.gate
            ? palette.display.accent
            : palette.processingPurple;
        return ListenableBuilder(
          listenable: store.hasDynamicsMeters
              ? store.dynamicsMeters
              : store.levelDb,
          builder: (context, _) {
            final meters = store.dynamicsMeters.value;
            final db = store.hasDynamicsMeters
                ? (kind == DynKind.gate ? meters?.gateIn : meters?.compIn) ??
                      double.nan
                : store.hasLevelMeter
                ? store.levelDb.value
                : double.nan;
            return IgnorePointer(
              child: U4DynGraph(
                dyn: dyn,
                levelDb: db,
                color: color,
                onThreshold: (_) {},
              ),
            );
          },
        );
      case ChannelTab.eq:
        return SizedBox.expand(
          child: ListenableBuilder(
            listenable: store.eqChanges,
            builder: (context, _) =>
                CustomPaint(painter: _EqPreviewPainter(store.eq, palette.display)),
          ),
        );
    }
  }
}

class _BottomNav extends StatelessWidget {
  final ChannelStore store;
  final ChannelTab tab;
  final ValueChanged<ChannelTab> onTab;
  final VoidCallback? onPlugins;
  const _BottomNav({
    required this.store,
    required this.tab,
    required this.onTab,
    this.onPlugins,
  });

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final tabs = _availableTabs(store);
    return Container(
      height: math.max(
        112,
        MediaQuery.textScalerOf(context).scale(15) * 1.3 + 14 + 8 + 48,
      ),
      decoration: BoxDecoration(
        color: palette.panel,
        border: Border(top: BorderSide(color: palette.line)),
      ),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          for (var i = 0; i < tabs.length; i++) ...[
            Expanded(
              child: _BottomCell(
                store: store,
                tab: tabs[i],
                active: tabs[i] == tab,
                onTap: () => onTab(tabs[i]),
              ),
            ),
            if (i < tabs.length - 1) Container(width: 1, color: palette.line),
          ],
          if (onPlugins case final open?) ...[
            Container(width: 1, color: palette.line),
            Expanded(child: _PluginEntry(onTap: open, narrow: true)),
          ],
        ],
      ),
    );
  }
}

class _BottomCell extends StatelessWidget {
  final ChannelStore store;
  final ChannelTab tab;
  final bool active;
  final VoidCallback onTap;
  const _BottomCell({
    required this.store,
    required this.tab,
    required this.active,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final off = _tabOff(store, tab);
    final status = _tabStatus(store, tab);
    return Semantics(
      button: true,
      excludeSemantics: true,
      selected: active,
      label: '${_tabLabels[tab]} processing',
      value: status == null ? null : status ? 'On' : 'Off',
      onTap: onTap,
      child: ConsoleFocus(onTap: onTap, child: GestureDetector(
        onTap: onTap,
        child: Container(
          color: active ? palette.navigationSelected : palette.navigationTile,
          foregroundDecoration: BoxDecoration(
            border: Border(
              top: BorderSide(
                color: active ? palette.navigationMark : Colors.transparent,
                width: AppDesign.spaceXs,
              ),
            ),
          ),
          padding: const EdgeInsets.all(AppDesign.spaceSm),
          child: Column(
            mainAxisAlignment: MainAxisAlignment.center,
            children: [
              ConsoleShrink(child: Text(
                _tabLabels[tab]!,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: AppDesign.text(
                  family: AppDesign.font,
                  size: AppDesign.body,
                  weight: FontWeight.w600,
                  color: active ? palette.accent : palette.mutedText,
                ),
              )),
              const SizedBox(height: AppDesign.spaceXs),
              Expanded(
                child: RepaintBoundary(
                  child: Opacity(
                    opacity: off ? palette.dimmed(.35) : 1,
                    child: _PhoneNavPreview(
                      store: store,
                      tab: tab,
                      active: active,
                    ),
                  ),
                ),
              ),
            ],
          ),
        ),
      ),),
    );
  }
}

// Live text reads the store at render time because closures over snapshots go stale.
String _eqFreqText(ChannelStore store, int band) {
  if (band == 0) return '${store.eq.hpfF.toStringAsFixed(0)} Hz';
  final bands = store.eq.bands;
  final b = bands.firstWhere((x) => x.band == band, orElse: () => bands.first);
  final f = b.f;
  return f >= 1000
      ? '${(f / 1000).toStringAsFixed(1)}k'
      : '${f.toStringAsFixed(0)} Hz';
}

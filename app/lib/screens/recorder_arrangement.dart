import 'dart:math' as math;
import 'dart:typed_data';
import 'dart:ui' show PointMode;

import 'package:material_ui/material_ui.dart';
import 'package:flutter/foundation.dart' show listEquals, setEquals;
import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';

import '../ui/console.dart';
import 'recorder.dart';

/// A shared time axis for all capture channels. No page-owned ticker: the
/// shell's recorder store supplies each new transport and meter snapshot.
class RecorderArrangement extends StatefulWidget {
  const RecorderArrangement({
    super.key,
    required this.store,
    required this.previewTakeId,
    required this.onLoopSelection,
    this.inputChannels = 0,
    this.inputNames = const {},
    this.inputSampleRate,
    this.enlargeWaveforms = false,
    this.fitRequest = 0,
    this.zoomRequest = 0,
    this.followRequest = 0,
    this.loopStartFrame,
    this.loopEndFrame,
  });
  final void Function(int start, int end, int total) onLoopSelection;
  // Actual selected audio-interface layout before the first take exists.
  final int inputChannels;
  final Map<int, String> inputNames;
  final double? inputSampleRate;
  final bool enlargeWaveforms;
  final int fitRequest, zoomRequest, followRequest;
  final int? loopStartFrame, loopEndFrame;
  final RecorderStore store;
  final String? previewTakeId;
  @override
  State<RecorderArrangement> createState() => _RecorderArrangementState();
}

class _RecorderArrangementState extends State<RecorderArrangement> {
  static const _maxZoom = 256.0;
  double _zoom = 1;
  bool _trackpadNavigation = false;
  Offset _trackpadFocus = Offset.zero;
  bool _followRecording = true;
  double? _loopStart;
  double? _loopEnd;

  /// Taps on Mute and Solo that the recorder has not answered yet, in order.
  /// They show at once and are sent one by one.
  final List<({String take, int? track, bool solo, bool on})> _mixTaps = [];
  bool _sendingMix = false;
  final _mixShown = ValueNotifier(0);

  void _changeMix(VoidCallback change) {
    setState(change);
    _mixShown.value++;
  }

  /// The host switches single tracks of a take on and off.
  bool get _canMix {
    final caps = widget.store.state['capabilities'];
    return caps is Map &&
        caps['track_mix'] == true &&
        widget.store.canOperate &&
        widget.previewTakeId != null &&
        widget.store.state['transport'] != 'recording';
  }

  Set<int> _mixed(bool solo) {
    final take = widget.previewTakeId;
    final all = widget.store.state['track_mix'];
    final mix = all is Map ? all[take] : null;
    final value = mix is Map ? mix[solo ? 'solo' : 'muted'] : null;
    final out = {
      if (value is List)
        for (final track in value)
          if (track is int) track,
    };
    for (final tap in _mixTaps) {
      if (tap.take != take || tap.solo != solo) continue;
      switch (tap.track) {
        case null:
          out.clear();
        case final track:
          tap.on ? out.add(track) : out.remove(track);
      }
    }
    return out;
  }

  void _mixTrack(int track, {required bool solo}) {
    if (!mounted) return;
    final take = widget.previewTakeId;
    if (take == null || !_canMix || !widget.store.connected) return;
    _changeMix(
      () => _mixTaps.add((
        take: take,
        track: track,
        solo: solo,
        on: !_mixed(solo).contains(track),
      )),
    );
    _sendMix();
  }

  void _hearAll() {
    if (!mounted) return;
    final take = widget.previewTakeId;
    if (take == null || !_canMix || !widget.store.connected) return;
    _changeMix(() {
      for (final solo in const [false, true]) {
        if (_mixed(solo).isNotEmpty) {
          _mixTaps.add((take: take, track: null, solo: solo, on: false));
        }
      }
    });
    _sendMix();
  }

  /// Also called when the recorder is done with something else.
  Future<void> _sendMix() async {
    // A tap from before the connection was lost does nothing after it.
    if (_mixTaps.isNotEmpty && !widget.store.connected) {
      _changeMix(_mixTaps.clear);
    }
    if (_sendingMix) return;
    _sendingMix = true;
    try {
      while (mounted && _mixTaps.isNotEmpty && !widget.store.pending) {
        final store = widget.store;
        if (!store.connected || !_canMix) {
          _changeMix(_mixTaps.clear);
          return;
        }
        final tap = _mixTaps.first;
        await store.command('set_track_mix', {
          'take_id': tap.take,
          'track': ?tap.track,
          tap.solo ? 'solo' : 'muted': tap.on,
        });
        if (!mounted) return;
        // The page tells what went wrong.
        _changeMix(
          () => store.error == null ? _mixTaps.remove(tap) : _mixTaps.clear(),
        );
      }
    } finally {
      _sendingMix = false;
    }
  }

  /// Where the keys want the take to play, until the recorder is there.
  double? _seekTo;
  Object? _seekTake;
  bool _seeking = false;

  /// Keys come faster than the recorder answers: only the last place counts.
  Future<void> _sendSeek() async {
    final state = widget.store.state;
    if (_seekTo != null &&
        (!widget.store.connected ||
            state['selected_take_id'] != _seekTake ||
            // Playback was left before the recorder had time for it.
            !'${state['input_mode']}'.toLowerCase().contains('soundcheck'))) {
      setState(() => _seekTo = null);
    }
    if (_seeking || _seekTo == null) return;
    _seeking = true;
    try {
      while (mounted && !widget.store.pending) {
        final to = _seekTo;
        if (to == null) return;
        final store = widget.store;
        await store.command('seek', {'position_frames': to.round()});
        if (!mounted) return;
        if (_seekTo == to || store.error != null || !store.connected) {
          setState(() => _seekTo = null);
        }
      }
    } finally {
      _seeking = false;
    }
  }

  /// [at] and [frames] are frames of the take.
  void _seekByKey(double at, double frames) {
    if (!widget.store.connected) return;
    final to = at.clamp(0.0, frames);
    setState(() {
      _seekTo = to;
      _seekTake = widget.store.state['selected_take_id'];
    });
    _scrollAfterLayout((position) {
      final x =
          to / frames * (position.maxScrollExtent + position.viewportDimension);
      final inside =
          x >= position.pixels &&
          x <= position.pixels + position.viewportDimension;
      return inside ? position.pixels : x - position.viewportDimension / 2;
    });
    _sendSeek();
  }

  static String _clock(double seconds) {
    final whole = seconds.floor();
    return '${whole ~/ 60}:${(whole % 60).toString().padLeft(2, '0')}';
  }

  void _openMix(BuildContext lane, int track, String title) {
    final take = widget.previewTakeId;
    showAnchoredPopover<void>(
      label: title,
      lane,
      width: AppDesign.touchTarget * 6,
      (_) => ListenableBuilder(
        listenable: Listenable.merge([widget.store, _mixShown]),
        builder: (context, _) {
          // It belongs to this track of this take, and closes with them.
          if (!mounted || widget.previewTakeId != take) {
            WidgetsBinding.instance.addPostFrameCallback((_) {
              if (context.mounted &&
                  ModalRoute.of(context)?.isCurrent == true) {
                Navigator.pop(context);
              }
            });
            return const SizedBox.shrink();
          }
          return _TrackMixPanel(
            title: title,
            muted: _mixed(false).contains(track),
            solo: _mixed(true).contains(track),
            onMute: () => _mixTrack(track, solo: false),
            onSolo: () => _mixTrack(track, solo: true),
            onAll: _mixed(false).isEmpty && _mixed(true).isEmpty
                ? null
                : _hearAll,
          );
        },
      ),
    );
  }

  /// Beside the lanes from this width, names have room for keys after them.
  static const _wideLabel = 200.0;

  /// Lane height follows the allocated box between these bounds; large
  /// targets keep every lane header at the 44 pt target.
  static const laneMax = 62.0;
  static const laneMinCompact = 34.0;
  static const rulerHeight = AppDesign.touchTarget;
  int? _selectedLane;
  final _horizontal = ScrollController(keepScrollOffset: false);
  final _vertical = ScrollController(keepScrollOffset: false);
  String? _requestKey;
  String? _desiredKey;
  bool _loadingPeaks = false;
  List<Map<String, dynamic>> _peaks = [];
  String? _peaksTake;
  List<Map<String, dynamic>> _overviewPeaks = [];
  String? _overviewKey;
  String? _peakError;

  final Map<int, Offset> _touches = {};
  bool _touchNavigation = false;
  double _pinchSpan = 1;
  double _pinchZoom = 1;
  double _pinchAnchor = 0;
  int _gestureRevision = 0;

  void _startPinch() {
    if (_touches.length != 2 || !_horizontal.hasClients) return;
    final points = _touches.values.toList();
    final focus = (points[0] + points[1]) / 2;
    final position = _horizontal.position;
    _pinchSpan = math.max(1, (points[0] - points[1]).distance);
    _pinchZoom = _zoom;
    _pinchAnchor =
        (position.pixels + focus.dx) /
        (position.maxScrollExtent + position.viewportDimension);
    setState(() {
      _touchNavigation = true;
      _followRecording = false;
      _loopStart = _loopEnd = null;
    });
  }

  void _movePinch() {
    if (!_touchNavigation || _touches.length != 2) return;
    final points = _touches.values.toList();
    final focus = (points[0] + points[1]) / 2;
    final next = (_pinchZoom * (points[0] - points[1]).distance / _pinchSpan)
        .clamp(1.0, _maxZoom);
    setState(() {
      _zoom = next;
      _followRecording = false;
    });
    _scrollAfterLayout(
      (position) =>
          _pinchAnchor *
              (position.maxScrollExtent + position.viewportDimension) -
          focus.dx,
    );
  }

  /// Scrolls once the new zoom has laid out, unless a newer gesture started.
  void _scrollAfterLayout(double Function(ScrollPosition position) target) {
    final revision = ++_gestureRevision;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || !_horizontal.hasClients || revision != _gestureRevision) {
        return;
      }
      final position = _horizontal.position;
      _horizontal.jumpTo(target(position).clamp(0.0, position.maxScrollExtent));
    });
  }

  void _releaseTouch(int pointer) {
    _touches.remove(pointer);
    if (_touches.length == 2) _startPinch();
    if (_touches.isEmpty && mounted) setState(() {});
  }

  @override
  void initState() {
    super.initState();
    _horizontal.addListener(_onScroll);
    widget.store
      ..addListener(_sendMix)
      ..addListener(_sendSeek);
  }

  @override
  void didUpdateWidget(covariant RecorderArrangement oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (!identical(oldWidget.store, widget.store)) {
      oldWidget.store
        ..removeListener(_sendMix)
        ..removeListener(_sendSeek);
      widget.store
        ..addListener(_sendMix)
        ..addListener(_sendSeek);
      _seekTo = null;
      _mixTaps.clear();
    }
    if (oldWidget.fitRequest != widget.fitRequest) {
      _setZoom(1);
    }
    if (oldWidget.zoomRequest != widget.zoomRequest) {
      _setZoom(_zoom * math.pow(2, widget.zoomRequest - oldWidget.zoomRequest));
    }
    if (oldWidget.followRequest != widget.followRequest) {
      _followRecording = true;
    }
    if (oldWidget.loopStartFrame != widget.loopStartFrame ||
        oldWidget.loopEndFrame != widget.loopEndFrame) {
      _loopStart = _loopEnd = null;
    }
    if (oldWidget.previewTakeId != widget.previewTakeId) {
      _peaks = [];
      _overviewPeaks = [];
      _overviewKey = null;
      _peakError = null;
      _requestKey = null;
      _desiredKey = null;
      _seekTo = null;
      _loopStart = null;
      _loopEnd = null;
      _followRecording = true;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted) return;
        if (_vertical.hasClients) _vertical.jumpTo(0);
        if (_horizontal.hasClients) _horizontal.jumpTo(0);
      });
      _touches.clear();
      _touchNavigation = false;
      _trackpadNavigation = false;
      _zoom = 1;
      _gestureRevision++;
    }
  }

  void _onScroll() {
    if (mounted) setState(() {});
  }

  void _setZoom(double value, {double? focusX}) {
    final next = value.clamp(1.0, _maxZoom);
    if (next == _zoom) return;
    final focus =
        focusX ??
        (_horizontal.hasClients
            ? _horizontal.position.viewportDimension / 2
            : 0);
    final anchor = _horizontal.hasClients
        ? (_horizontal.offset + focus) /
              (_horizontal.position.maxScrollExtent +
                  _horizontal.position.viewportDimension)
        : 0.0;
    setState(() {
      _zoom = next;
      _followRecording = false;
    });
    _scrollAfterLayout(
      (position) => next == 1
          ? 0.0
          : anchor * (position.maxScrollExtent + position.viewportDimension) -
                focus,
    );
  }

  Widget _wheelSurface(Widget child) =>
      Listener(onPointerSignal: _wheel, child: child);

  void _wheel(PointerSignalEvent event) {
    if (event is! PointerScrollEvent || !_horizontal.hasClients) return;
    final keys = HardwareKeyboard.instance;
    final zoom = keys.isControlPressed || keys.isMetaPressed;
    if (!zoom && !keys.isShiftPressed) {
      if (_followRecording) setState(() => _followRecording = false);
      return;
    }
    GestureBinding.instance.pointerSignalResolver.register(event, (resolved) {
      final wheel = resolved as PointerScrollEvent;
      final delta = wheel.scrollDelta.dy != 0
          ? wheel.scrollDelta.dy
          : wheel.scrollDelta.dx;
      if (!zoom) {
        setState(() => _followRecording = false);
        _horizontal.jumpTo(
          (_horizontal.offset + delta).clamp(
            0.0,
            _horizontal.position.maxScrollExtent,
          ),
        );
        return;
      }
      _setZoom(
        _zoom * math.exp((-delta * .004).clamp(-1.0, 1.0)),
        focusX: wheel.localPosition.dx - _horizontal.offset,
      );
    });
  }

  void _trackpadStart(PointerPanZoomStartEvent event) {
    if (!_horizontal.hasClients) return;
    final position = _horizontal.position;
    _trackpadFocus = event.localPosition;
    _pinchZoom = _zoom;
    _pinchAnchor =
        (position.pixels + _trackpadFocus.dx) /
        (position.maxScrollExtent + position.viewportDimension);
    setState(() {
      _trackpadNavigation = true;
      _followRecording = false;
    });
  }

  void _trackpadUpdate(PointerPanZoomUpdateEvent event) {
    if (!_trackpadNavigation) return;
    setState(() => _zoom = (_pinchZoom * event.scale).clamp(1.0, _maxZoom));
    if (_vertical.hasClients) {
      _vertical.jumpTo(
        (_vertical.offset - event.panDelta.dy).clamp(
          0.0,
          _vertical.position.maxScrollExtent,
        ),
      );
    }
    _scrollAfterLayout(
      (position) =>
          _pinchAnchor *
              (position.maxScrollExtent + position.viewportDimension) -
          _trackpadFocus.dx -
          event.pan.dx,
    );
  }

  @override
  void dispose() {
    widget.store
      ..removeListener(_sendMix)
      ..removeListener(_sendSeek);
    _mixShown.dispose();
    _horizontal.dispose();
    _vertical.dispose();
    super.dispose();
  }

  void _requestVisible(
    String? id,
    double frames,
    double width,
    double viewport,
    int takeFrames, {
    required double rate,
    bool live = false,
    int refreshFrames = 1,
  }) {
    if (id == null || takeFrames <= 0 || viewport <= 0) return;
    final offset = _horizontal.hasClients ? _horizontal.offset : 0.0;
    final visibleStart = (offset / width * frames).floor().clamp(0, takeFrames);
    final start = live
        ? visibleStart ~/ refreshFrames * refreshFrames
        : visibleStart;
    final published = live
        ? takeFrames ~/ refreshFrames * refreshFrames
        : takeFrames;
    final end = ((offset + viewport) / width * frames).ceil().clamp(
      0,
      published,
    );
    if (end <= start) return;
    final key = '$id:$start:$end:${viewport.round()}';
    // What is drawn stays in its place until the new part is there.
    if (_peaksTake != id) {
      _peaksTake = id;
      _peaks = [];
    }
    if (_desiredKey != key && !live) _peakError = null;
    _desiredKey = key;
    if (key == _requestKey || _loadingPeaks) return;
    _requestKey = key;
    _loadingPeaks = true;
    WidgetsBinding.instance.addPostFrameCallback(
      (_) => _loadPeaks(key, id, start, end, frames / width, rate, live: live),
    );
  }

  /// The peaks between two frames. The host reads a narrow range from the
  /// audio itself, so that one is asked for in parts.
  Future<List<Map<String, dynamic>>> _fetch(
    String id,
    int start,
    int end,
    double framesPerBucket,
    double rate,
  ) async {
    final most = framesPerBucket < rate / 40
        ? 1000000
        : math.max(1000000, (2048 * framesPerBucket).floor());
    final chunks = <Map<String, dynamic>>[];
    for (var from = start; from < end; from += most) {
      final to = math.min(end, from + most);
      final buckets = math.min(
        to - from,
        ((to - from) / framesPerBucket).ceil(),
      );
      chunks.add(
        await widget.store.waveform(id, from, to, buckets.clamp(1, 2048)),
      );
    }
    return chunks;
  }

  static bool _unfinished(List<Map<String, dynamic>> chunks) =>
      chunks.any((chunk) => chunk['complete'] == false);

  /// Until more of the peaks of an older take may be ready.
  static const _peaksPause = Duration(milliseconds: 700);

  Future<void> _loadPeaks(
    String key,
    String id,
    int start,
    int end,
    double framesPerPixel,
    double rate, {
    required bool live,
  }) async {
    _loadingPeaks = true;
    var again = false;
    try {
      final chunks = await _fetch(id, start, end, framesPerPixel, rate);
      if (mounted &&
          (_desiredKey == key || live && widget.previewTakeId == id)) {
        again = !live && _unfinished(chunks);
        setState(() {
          _peaks = chunks;
          _peakError = null;
        });
      }
    } catch (_) {
      if (mounted && _desiredKey == key) {
        setState(() {
          _peaks = [];
          _peakError = live
              ? 'Live waveforms are unavailable; recording continues.'
              : 'Waveform peaks are unavailable for this take.';
        });
      }
    } finally {
      _loadingPeaks = false;
      if (mounted && _desiredKey != key) setState(() {});
    }
    if (!again) return;
    await Future<void>.delayed(_peaksPause);
    if (mounted && _requestKey == key && _desiredKey == key && !_loadingPeaks) {
      await _loadPeaks(key, id, start, end, framesPerPixel, rate, live: live);
    }
  }

  void _requestOverview(String? id, int frames, double rate) {
    final key = '$id:$frames';
    if (id == null || frames <= 0 || key == _overviewKey) return;
    _overviewKey = key;
    _overviewPeaks = [];
    WidgetsBinding.instance.addPostFrameCallback((_) async {
      try {
        while (mounted && _overviewKey == key) {
          final chunks = await _fetch(id, 0, frames, frames / 512, rate);
          if (!mounted || _overviewKey != key) return;
          setState(() => _overviewPeaks = chunks);
          if (!_unfinished(chunks)) return;
          await Future<void>.delayed(_peaksPause);
        }
      } catch (_) {
        // An unavailable overview stays empty; the main waveform has its own
        // retry action and never substitutes synthetic samples.
      }
    });
  }

  double get _waveformGain =>
      widget.enlargeWaveforms ? math.pow(10, 24 / 20).toDouble() : 1;

  void _retryWaveform() => setState(() {
    _requestKey = null;
    _peakError = null;
  });

  Widget? _headers;
  (ConsolePalette, double, int?, bool, bool)? _headersOf;
  List<String?> _headerNames = const [];
  Set<int> _headerMuted = const {}, _headerSolo = const {};

  /// The names beside the lanes. The same widget again while nothing in them
  /// changed, because the position moves many times a second.
  Widget _laneHeaders(
    ConsolePalette p,
    double height,
    List<String?> names, {
    required Set<int> muted,
    required Set<int> solo,
    required bool keys,
  }) {
    final canMix = _canMix;
    final of = (p, height, _selectedLane, canMix, keys);
    final known = _headers;
    if (known != null &&
        _headersOf == of &&
        listEquals(_headerNames, names) &&
        setEquals(_headerMuted, muted) &&
        setEquals(_headerSolo, solo)) {
      return known;
    }
    _headersOf = of;
    _headerNames = names;
    _headerMuted = muted;
    _headerSolo = solo;
    return _headers = RepaintBoundary(
      child: Column(
        children: [
          const SizedBox(height: rulerHeight),
          for (final (i, name) in names.indexed)
            _LaneHeader(
              palette: p,
              height: height,
              index: i,
              name: name,
              color: _channelColor(p, i),
              selected: _selectedLane == i,
              muted: muted.contains(i),
              solo: solo.contains(i),
              silent: _silent(i, muted, solo),
              onMute: canMix && keys ? () => _mixTrack(i, solo: false) : null,
              onSolo: canMix && keys ? () => _mixTrack(i, solo: true) : null,
              onSelect: canMix && !keys
                  ? (lane, title) => _openMix(lane, i, title)
                  : (_, _) => setState(
                      () => _selectedLane = _selectedLane == i ? null : i,
                    ),
            ),
        ],
      ),
    );
  }

  static bool _silent(int track, Set<int> muted, Set<int> solo) =>
      muted.contains(track) || solo.isNotEmpty && !solo.contains(track);

  Color _channelColor(ConsolePalette p, int i) {
    final colors = [
      p.arrangementGold,
      p.meter,
      p.arrangementBlue,
      p.arrangementOrange,
      p.arrangementPurple,
      p.arrangementGrey,
    ];
    return p.readable(colors[i % colors.length]);
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: widget.store.live,
    builder: (context, _) => _arrangement(context),
  );

  Widget _arrangement(BuildContext context) {
    final p = ConsolePalette.of(context);
    final s = widget.store.state;
    final caps = s['capabilities'] is Map ? s['capabilities'] as Map : const {};
    final recording = s['transport'] == 'recording';
    final take = widget.store.takes
        .where((t) => t['id'] == widget.previewTakeId)
        .firstOrNull;
    final laneSource = recording
        ? s
        : take ??
              (widget.previewTakeId == null ||
                      '${s['transport']}'.toLowerCase().contains('record')
                  ? s
                  : const <String, dynamic>{});
    final names = !recording && take == null && widget.inputChannels > 0
        ? widget.inputNames
        : recorderChannelNames(
            take ??
                {
                  ...laneSource,
                  'channel_names':
                      (s['channel_names'] is List &&
                          (s['channel_names'] as List).isNotEmpty)
                      ? s['channel_names']
                      : s['capture_channel_names'] ??
                            laneSource['channel_names'],
                },
          );
    final knownRate =
        (!recording && take == null ? widget.inputSampleRate : null) ??
        (take?['sample_rate'] as num?)?.toDouble() ??
        (s['sample_rate'] as num?)?.toDouble();
    final rateKnown = knownRate != null && knownRate > 0;
    final laneCount = rateKnown
        ? (!recording && take == null && widget.inputChannels > 0
              ? widget.inputChannels
              : recorderChannelCount(laneSource))
        : 0;
    // Arithmetic placeholder only; no tracks or sample-rate claim until known.
    final rate = rateKnown ? knownRate : 1.0;
    final active =
        '${s['input_mode']}'.toLowerCase().contains('soundcheck') ||
        '${s['transport']}'.toLowerCase().contains('record');
    final prepared =
        '${s['input_mode']}'.toLowerCase().contains('soundcheck') &&
        widget.previewTakeId == s['selected_take_id'];
    final recordedFrames = (s['recorded_frames'] as num?)?.toInt() ?? 0;
    final frames = recording
        ? math.max(
            rate * 30,
            ((recordedFrames + 1) / (rate * 30)).ceil() * rate * 30,
          )
        : math.max(
            1.0,
            (take?['duration_frames'] as num?)?.toDouble() ??
                (active ? (s['recorded_frames'] as num?)?.toDouble() : null) ??
                rate * 30,
          );
    final position =
        (s['transport'] == 'recording'
                ? s['recorded_frames']
                : s['position_frames'])
            as num?;
    final current = (active ? (_seekTo ?? position?.toDouble() ?? 0) : 0.0)
        .clamp(0.0, frames);
    final enabled = widget.store.connected && !widget.store.pending;
    final canSeek = enabled && prepared && caps['seek'] == true;
    final canLoop = enabled && prepared && caps['loop'] == true;
    // Kept while the recorder is busy, or a key would lose its place.
    final keysSeek = prepared && caps['seek'] == true && !recording;
    void step(double seconds) =>
        _seekByKey((_seekTo ?? current) + seconds * rate, frames);
    return LayoutBuilder(
      builder: (context, arrangementConstraints) {
        // Never narrower than a short name or the two keys above the names.
        final labelWidth = (arrangementConstraints.maxWidth * .2).clamp(
          AppDesign.touchTarget * 2 + AppDesign.spaceXl,
          220.0,
        );
        // A phone on its side has room for one line.
        final short =
            arrangementConstraints.maxHeight < AppDesign.touchTarget * 4;
        final overviewHeight = ConsoleDensity.of(context).largeTargets
            ? 72.0
            : 64.0;
        // Three tracks in view come before the overview of the whole take.
        final overview =
            arrangementConstraints.maxHeight >=
            rulerHeight + overviewHeight + AppDesign.touchTarget * 3;
        return ColoredBox(
          color: p.panel,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              if (laneCount == 0)
                Expanded(
                  child: Center(
                    child: Padding(
                      padding: EdgeInsets.all(short ? AppDesign.spaceXs : 24),
                      child: Column(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          if (!short) ...[
                            Icon(
                              Icons.graphic_eq,
                              size: 40,
                              color: p.mutedText,
                            ),
                            const SizedBox(height: 12),
                          ],
                          ConsoleText(
                            take == null
                                ? 'No tracks yet'
                                : 'Track layout unavailable',
                            textAlign: TextAlign.center,
                            role: ConsoleTextRole.sectionTitle,
                          ),
                          if (!short) ...[
                            const SizedBox(height: 8),
                            Text(
                              take == null
                                  ? 'Tracks will appear when recording starts.'
                                  : 'This take does not have a usable track layout.',
                              textAlign: TextAlign.center,
                              style: TextStyle(color: p.mutedText),
                            ),
                          ],
                        ],
                      ),
                    ),
                  ),
                )
              else
                Expanded(
                  child: LayoutBuilder(
                    builder: (context, constraints) {
                      final viewport = math.max(
                        1.0,
                        constraints.maxWidth - labelWidth,
                      );
                      final minLane = ConsoleDensity.of(context).largeTargets
                          ? AppDesign.touchTarget
                          : laneMinCompact;
                      final laneHeight =
                          ((constraints.maxHeight - rulerHeight) / laneCount)
                              .clamp(minLane, laneMax)
                              .toDouble();
                      final width = math.max(viewport, viewport * _zoom);
                      // Gesture navigation owns both axes while it runs.
                      final scrollPhysics =
                          _trackpadNavigation ||
                              _touchNavigation && _touches.isNotEmpty
                          ? const NeverScrollableScrollPhysics()
                          : null;
                      final scrollOffset = _horizontal.hasClients
                          ? _horizontal.offset
                          : 0.0;
                      _requestVisible(
                        recording
                            ? s['selected_take_id'] as String?
                            : take?['id'] as String?,
                        frames,
                        width,
                        constraints.maxWidth - labelWidth,
                        recording
                            ? recordedFrames
                            : (take?['duration_frames'] as num?)?.toInt() ?? 0,
                        rate: rate,
                        live: recording,
                        // Four times a second, or once for each new pixel.
                        refreshFrames: math.max(
                          1,
                          math.max(rate / 4, frames / width).round(),
                        ),
                      );
                      if (recording && _followRecording) {
                        WidgetsBinding.instance.addPostFrameCallback((_) {
                          if (!mounted ||
                              !_horizontal.hasClients ||
                              !_followRecording) {
                            return;
                          }
                          final target =
                              (current / frames * width - viewport * .8).clamp(
                                0.0,
                                _horizontal.position.maxScrollExtent,
                              );
                          if ((_horizontal.offset - target).abs() > .5) {
                            _horizontal.jumpTo(target);
                          }
                        });
                      }
                      final muted = _canMix ? _mixed(false) : const <int>{};
                      final solo = _canMix ? _mixed(true) : const <int>{};
                      final colors = [
                        for (var i = 0; i < laneCount; i++)
                          _silent(i, muted, solo)
                              ? p.disabledText
                              : _channelColor(p, i),
                      ];
                      final mixed = muted.isNotEmpty || solo.isNotEmpty;
                      _requestOverview(
                        recording ? null : take?['id'] as String?,
                        (take?['duration_frames'] as num?)?.toInt() ?? 0,
                        rate,
                      );
                      return Stack(
                        children: [
                          SingleChildScrollView(
                            controller: _vertical,
                            physics: scrollPhysics,
                            scrollDirection: Axis.vertical,
                            child: Row(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [
                                SizedBox(
                                  width: labelWidth,
                                  child: _laneHeaders(
                                    p,
                                    laneHeight,
                                    [
                                      for (var i = 0; i < laneCount; i++)
                                        names[i],
                                    ],
                                    muted: muted,
                                    solo: solo,
                                    // Both keys and a name beside them.
                                    keys:
                                        labelWidth >= _wideLabel &&
                                        laneHeight >= AppDesign.touchTarget,
                                  ),
                                ),
                                Expanded(
                                  child: NotificationListener<ScrollStartNotification>(
                                    onNotification: (notification) {
                                      if (notification.dragDetails != null &&
                                          _followRecording) {
                                        setState(
                                          () => _followRecording = false,
                                        );
                                      }
                                      return false;
                                    },
                                    child: Listener(
                                      onPointerPanZoomStart: _trackpadStart,
                                      onPointerPanZoomUpdate: _trackpadUpdate,
                                      onPointerPanZoomEnd: (_) => setState(
                                        () => _trackpadNavigation = false,
                                      ),
                                      onPointerDown: (event) {
                                        if (_touches.isEmpty) {
                                          _touchNavigation = false;
                                        }
                                        _touches[event.pointer] =
                                            event.localPosition;
                                        _startPinch();
                                      },
                                      onPointerMove: (event) {
                                        if (!_touches.containsKey(
                                          event.pointer,
                                        )) {
                                          return;
                                        }
                                        _touches[event.pointer] =
                                            event.localPosition;
                                        _movePinch();
                                      },
                                      onPointerUp: (event) =>
                                          _releaseTouch(event.pointer),
                                      onPointerCancel: (event) =>
                                          _releaseTouch(event.pointer),
                                      child: SingleChildScrollView(
                                        physics: scrollPhysics,
                                        controller: _horizontal,
                                        scrollDirection: Axis.horizontal,
                                        child: SizedBox(
                                          width: width,
                                          height:
                                              rulerHeight +
                                              laneHeight * laneCount,
                                          child: GestureDetector(
                                            behavior: HitTestBehavior.opaque,
                                            onDoubleTap: () {
                                              if (!_touchNavigation) {
                                                _setZoom(1);
                                              }
                                            },
                                            onTapUp: canSeek
                                                ? (d) {
                                                    if (_touchNavigation) {
                                                      return;
                                                    }
                                                    widget.store.command(
                                                      'seek',
                                                      {
                                                        'position_frames':
                                                            (d.localPosition.dx /
                                                                    width *
                                                                    frames)
                                                                .round(),
                                                      },
                                                    );
                                                  }
                                                : null,
                                            onLongPressStart: canLoop
                                                ? (d) {
                                                    if (_touchNavigation) {
                                                      return;
                                                    }
                                                    setState(() {
                                                      _loopStart =
                                                          (d.localPosition.dx /
                                                                  width)
                                                              .clamp(0, 1);
                                                      _loopEnd = _loopStart;
                                                    });
                                                  }
                                                : null,
                                            onLongPressMoveUpdate: canLoop
                                                ? (d) {
                                                    if (_touchNavigation) {
                                                      return;
                                                    }
                                                    setState(
                                                      () => _loopEnd =
                                                          (d.localPosition.dx /
                                                                  width)
                                                              .clamp(0, 1),
                                                    );
                                                  }
                                                : null,
                                            onLongPressEnd: canLoop
                                                ? (_) {
                                                    if (_touchNavigation) {
                                                      return;
                                                    }
                                                    if (_loopStart != null &&
                                                        _loopEnd != null) {
                                                      widget.onLoopSelection(
                                                        (math.min(
                                                                  _loopStart!,
                                                                  _loopEnd!,
                                                                ) *
                                                                frames)
                                                            .round(),
                                                        (math.max(
                                                                  _loopStart!,
                                                                  _loopEnd!,
                                                                ) *
                                                                frames)
                                                            .round(),
                                                        frames.round(),
                                                      );
                                                    }
                                                  }
                                                : null,
                                            child: _wheelSurface(
                                              // Each in a layer of its own:
                                              // the waveforms cost most and
                                              // change least.
                                              Stack(
                                                fit: StackFit.expand,
                                                children: [
                                                  RepaintBoundary(
                                                    child: CustomPaint(
                                                      painter: _LanesPainter(
                                                        palette: p,
                                                        laneHeight: laneHeight,
                                                        colors: colors,
                                                        clip: recording
                                                            ? recordedFrames /
                                                                  frames
                                                            : take == null
                                                            ? 0
                                                            : 1,
                                                      ),
                                                    ),
                                                  ),
                                                  RepaintBoundary(
                                                    child: CustomPaint(
                                                      painter: _TimelinePainter(
                                                        palette: p,
                                                        laneHeight: laneHeight,
                                                        frames: frames,
                                                        rate: rate,
                                                        visibleStart:
                                                            scrollOffset /
                                                            width,
                                                        visibleEnd:
                                                            (scrollOffset +
                                                                viewport) /
                                                            width,
                                                        laneCount: laneCount,
                                                        loopStart:
                                                            _loopStart ??
                                                            (widget.loopStartFrame ==
                                                                    null
                                                                ? null
                                                                : widget.loopStartFrame! /
                                                                      frames),
                                                        loopEnd:
                                                            _loopEnd ??
                                                            (widget.loopEndFrame ==
                                                                    null
                                                                ? null
                                                                : widget.loopEndFrame! /
                                                                      frames),
                                                      ),
                                                    ),
                                                  ),
                                                  RepaintBoundary(
                                                    child: CustomPaint(
                                                      painter: _WavesPainter(
                                                        palette: p,
                                                        waveformGain:
                                                            _waveformGain,
                                                        laneHeight: laneHeight,
                                                        frames: frames,
                                                        peaks: _peaks,
                                                        colors: colors,
                                                      ),
                                                    ),
                                                  ),
                                                  RepaintBoundary(
                                                    child: CustomPaint(
                                                      painter: _PositionPainter(
                                                        p,
                                                        current / frames,
                                                      ),
                                                    ),
                                                  ),
                                                ],
                                              ),
                                            ),
                                          ),
                                        ),
                                      ),
                                    ),
                                  ),
                                ),
                              ],
                            ),
                          ),
                          if (_peakError != null)
                            Positioned(
                              top: rulerHeight + 8,
                              right: 8,
                              child: Tooltip(
                                message: _peakError!,
                                child: ConsoleButton(
                                  label: 'Retry waveform',
                                  icon: Icons.refresh,
                                  onPressed: _retryWaveform,
                                ),
                              ),
                            ),
                          Positioned(
                            left: 0,
                            top: 0,
                            width: labelWidth,
                            height: rulerHeight,
                            child: ColoredBox(
                              color: p.well,
                              child: Row(
                                children: [
                                  Expanded(
                                    child: labelWidth < _wideLabel
                                        ? const SizedBox.shrink()
                                        : mixed
                                        ? ConsoleKey(
                                            label: 'All on',
                                            semanticLabel: 'Hear all tracks',
                                            horizontalPadding:
                                                AppDesign.spaceSm,
                                            onPressed: _hearAll,
                                          )
                                        : Padding(
                                            padding: const EdgeInsets.only(
                                              left: AppDesign.spaceMd,
                                            ),
                                            child: ConsoleText(
                                              '$laneCount tracks',
                                              role: ConsoleTextRole.caption,
                                              tone: ConsoleTextTone.muted,
                                              maxLines: 1,
                                              overflow: TextOverflow.ellipsis,
                                            ),
                                          ),
                                  ),
                                  ConsoleIconButton(
                                    label: 'Zoom out',
                                    onPressed: _zoom > 1
                                        ? () => _setZoom(_zoom / 2)
                                        : null,
                                    child: const Icon(Icons.remove),
                                  ),
                                  ConsoleIconButton(
                                    label: 'Zoom in',
                                    onPressed: _zoom < _maxZoom
                                        ? () => _setZoom(_zoom * 2)
                                        : null,
                                    child: const Icon(Icons.add),
                                  ),
                                ],
                              ),
                            ),
                          ),
                          Positioned(
                            left: labelWidth,
                            top: 0,
                            right: 0,
                            height: rulerHeight,
                            child: Semantics(
                              slider: keysSeek,
                              label: keysSeek ? 'Position' : null,
                              value: keysSeek
                                  ? '${_clock(current / rate)} of ${_clock(frames / rate)}'
                                  : null,
                              increasedValue: keysSeek
                                  ? _clock(
                                      math.min(frames, current + rate * 5) /
                                          rate,
                                    )
                                  : null,
                              decreasedValue: keysSeek
                                  ? _clock(
                                      math.max(0, current - rate * 5) / rate,
                                    )
                                  : null,
                              onIncrease: keysSeek ? () => step(5) : null,
                              onDecrease: keysSeek ? () => step(-5) : null,
                              child: ConsoleFocus(
                                onStep: !keysSeek
                                    ? null
                                    : (on) {
                                        final by =
                                            HardwareKeyboard
                                                .instance
                                                .isShiftPressed
                                            ? 1.0
                                            : 5.0;
                                        step(on ? by : -by);
                                      },
                                onEnd: !keysSeek
                                    ? null
                                    : (last) =>
                                          _seekByKey(last ? frames : 0, frames),
                                child: IgnorePointer(
                                  child: ClipRect(
                                    child: CustomPaint(
                                      painter: _StickyRulerPainter(
                                        p,
                                        frames,
                                        rate,
                                        current,
                                        width,
                                        scrollOffset,
                                      ),
                                    ),
                                  ),
                                ),
                              ),
                            ),
                          ),
                        ],
                      );
                    },
                  ),
                ),
              // The zoom keys stay without it.
              if (laneCount > 0 && overview)
                SizedBox(
                  height: overviewHeight,
                  child: LayoutBuilder(
                    builder: (context, box) {
                      final view = math.max(1.0, box.maxWidth - labelWidth);
                      final total = view * _zoom;
                      final offset = _horizontal.hasClients
                          ? _horizontal.offset
                          : 0.0;
                      void free() {
                        if (_followRecording) {
                          setState(() => _followRecording = false);
                        }
                      }

                      void move(double x, double overviewWidth) {
                        free();
                        if (_horizontal.hasClients) {
                          _horizontal.jumpTo(
                            (x / math.max(1, overviewWidth) * total - view / 2)
                                .clamp(
                                  0.0,
                                  _horizontal.position.maxScrollExtent,
                                ),
                          );
                        }
                      }

                      if (_peakError != null) {
                        return Row(
                          children: [
                            const SizedBox(width: AppDesign.spaceMd),
                            Expanded(
                              child: ConsoleText(
                                _peakError!,
                                role: ConsoleTextRole.caption,
                                tone: ConsoleTextTone.warning,
                                maxLines: 2,
                                overflow: TextOverflow.ellipsis,
                              ),
                            ),
                            ConsoleButton(
                              variant: ConsoleButtonVariant.quiet,
                              onPressed: _retryWaveform,
                              label: 'Retry waveform',
                            ),
                            const SizedBox(width: AppDesign.spaceMd),
                          ],
                        );
                      }
                      return Padding(
                        padding: AppDesign.panelPadding,
                        child: LayoutBuilder(
                          builder: (context, overviewBox) => ConsoleScrollMap(
                            label: 'Shown part',
                            controller: _horizontal,
                            view: view,
                            total: total,
                            text: (from, to) =>
                                '${_clock(from * frames / rate)} to '
                                '${_clock(to * frames / rate)}',
                            onMove: free,
                            child: GestureDetector(
                              behavior: HitTestBehavior.opaque,
                              onTapDown: (d) => move(
                                d.localPosition.dx,
                                overviewBox.maxWidth,
                              ),
                              onHorizontalDragUpdate: (d) => move(
                                d.localPosition.dx,
                                overviewBox.maxWidth,
                              ),
                              child: Stack(
                                fit: StackFit.expand,
                                children: [
                                  RepaintBoundary(
                                    child: CustomPaint(
                                      painter: _OverviewPainter(
                                        p,
                                        _overviewPeaks,
                                        frames,
                                        laneCount,
                                        _waveformGain,
                                      ),
                                    ),
                                  ),
                                  RepaintBoundary(
                                    child: CustomPaint(
                                      painter: _OverviewViewPainter(
                                        p,
                                        offset / total,
                                        (view / total).clamp(0, 1).toDouble(),
                                        current / frames,
                                      ),
                                    ),
                                  ),
                                ],
                              ),
                            ),
                          ),
                        ),
                      );
                    },
                  ),
                ),
            ],
          ),
        );
      },
    );
  }
}

class _StickyRulerPainter extends CustomPainter {
  final ConsolePalette palette;
  final double frames, rate, position, timelineWidth, offset;
  const _StickyRulerPainter(
    this.palette,
    this.frames,
    this.rate,
    this.position,
    this.timelineWidth,
    this.offset,
  );
  @override
  void paint(Canvas canvas, Size size) {
    canvas.save();
    canvas.translate(-offset, 0);
    final ruler = Size(timelineWidth, _RecorderArrangementState.rulerHeight);
    canvas.drawRect(Offset.zero & ruler, Paint()..color = palette.well);
    _TimelinePainter(
      palette: palette,
      laneHeight: 0,
      frames: frames,
      rate: rate,
      visibleStart: offset / timelineWidth,
      visibleEnd: (offset + size.width) / timelineWidth,
      laneCount: 0,
    ).paint(canvas, ruler);
    _PositionPainter(palette, position / frames).paint(canvas, ruler);
    canvas.restore();
  }

  @override
  bool shouldRepaint(covariant _StickyRulerPainter oldDelegate) =>
      palette != oldDelegate.palette ||
      frames != oldDelegate.frames ||
      rate != oldDelegate.rate ||
      position != oldDelegate.position ||
      timelineWidth != oldDelegate.timelineWidth ||
      offset != oldDelegate.offset;
}

/// The lanes and the length of the take on them.
class _LanesPainter extends CustomPainter {
  const _LanesPainter({
    required this.palette,
    required this.laneHeight,
    required this.colors,
    required this.clip,
  });
  final ConsolePalette palette;
  final double laneHeight;
  final List<Color> colors;

  /// Part of the width that is recorded.
  final double clip;

  @override
  void paint(Canvas canvas, Size size) {
    canvas.drawRect(Offset.zero & size, Paint()..color = palette.well);
    for (var i = 0; i < colors.length; i++) {
      final y = _RecorderArrangementState.rulerHeight + i * laneHeight;
      canvas.drawRect(
        Rect.fromLTWH(0, y, size.width, laneHeight),
        Paint()
          ..color = i.isEven
              ? palette.arrangementLane
              : palette.arrangementLaneAlt,
      );
      if (clip > 0) {
        final clipWidth = (clip * size.width).clamp(0.0, size.width);
        final rect = RRect.fromRectAndRadius(
          Rect.fromLTWH(2, y + 3, math.max(0, clipWidth - 4), laneHeight - 6),
          const Radius.circular(AppDesign.spaceXs),
        );
        canvas.drawRRect(
          rect,
          Paint()..color = colors[i].withValues(alpha: .16),
        );
        canvas.drawRRect(
          rect.deflate(.5),
          Paint()
            ..style = PaintingStyle.stroke
            ..color = colors[i].withValues(alpha: .45),
        );
      }
    }
  }

  @override
  bool shouldRepaint(covariant _LanesPainter old) =>
      old.palette != palette ||
      old.laneHeight != laneHeight ||
      old.clip != clip ||
      !listEquals(old.colors, colors);
}

/// Where the take plays or records, from 0 to 1.
class _PositionPainter extends CustomPainter {
  const _PositionPainter(this.palette, this.position);
  final ConsolePalette palette;
  final double position;

  @override
  void paint(Canvas canvas, Size size) {
    final x = position * size.width;
    final triangle = Path()
      ..moveTo(x - 7, 0)
      ..lineTo(x + 7, 0)
      ..lineTo(x, 10)
      ..close();
    canvas.drawPath(triangle, Paint()..color = palette.accent);
    canvas.drawLine(
      Offset(x, 0),
      Offset(x, size.height),
      Paint()
        ..color = palette.accent
        ..strokeWidth = 2,
    );
  }

  @override
  bool shouldRepaint(covariant _PositionPainter old) =>
      old.palette != palette || old.position != position;
}

/// The times and the loop.
class _TimelinePainter extends CustomPainter {
  const _TimelinePainter({
    required this.palette,
    required this.laneHeight,
    required this.frames,
    required this.rate,
    required this.visibleStart,
    required this.visibleEnd,
    required this.laneCount,
    this.loopStart,
    this.loopEnd,
  });
  final ConsolePalette palette;
  final double laneHeight;
  final int laneCount;
  final double frames, rate, visibleStart, visibleEnd;
  final double? loopStart, loopEnd;
  @override
  void paint(Canvas canvas, Size size) {
    if (loopStart != null && loopEnd != null) {
      canvas.drawRect(
        Rect.fromLTRB(
          math.min(loopStart!, loopEnd!) * size.width,
          _RecorderArrangementState.rulerHeight - 12,
          math.max(loopStart!, loopEnd!) * size.width,
          _RecorderArrangementState.rulerHeight,
        ),
        Paint()..color = palette.accent,
      );
      canvas.drawRect(
        Rect.fromLTRB(
          math.min(loopStart!, loopEnd!) * size.width,
          0,
          math.max(loopStart!, loopEnd!) * size.width,
          size.height,
        ),
        Paint()..color = palette.selectionFill,
      );
    }
    final grid = Paint()
      ..color = palette.line
      ..strokeWidth = 1;
    for (var i = 0; i <= laneCount; i++) {
      final y = _RecorderArrangementState.rulerHeight + i * laneHeight;
      canvas.drawLine(Offset(0, y), Offset(size.width, y), grid);
    }
    final duration = frames / rate;
    final desiredStep = duration / size.width * 120;
    final magnitude = math.pow(10, (math.log(desiredStep) / math.ln10).floor());
    final normalized = desiredStep / magnitude;
    final step =
        magnitude *
        (normalized <= 1
            ? 1
            : normalized <= 2
            ? 2
            : normalized <= 5
            ? 5
            : 10);
    final firstTick = (visibleStart * duration / step).floor();
    final lastTick = (visibleEnd * duration / step).ceil();
    for (var i = firstTick; i <= lastTick; i++) {
      final seconds = i * step;
      final x = seconds / duration * size.width;
      canvas.drawLine(Offset(x, 0), Offset(x, size.height), grid);
      final digits = step < 1
          ? math.max(1, -(math.log(step) / math.ln10).floor())
          : 0;
      final secondsLabel = (seconds % 60)
          .toStringAsFixed(digits)
          .padLeft(digits == 0 ? 2 : digits + 3, '0');
      final text = TextPainter(
        text: TextSpan(
          text: '${seconds ~/ 60}:$secondsLabel',
          style: AppDesign.type(AppDesign.body, color: palette.recorderMuted),
        ),
        textDirection: TextDirection.ltr,
      )..layout();
      text.paint(canvas, Offset(x + 4, 9));
    }
  }

  @override
  bool shouldRepaint(covariant _TimelinePainter old) =>
      old.laneHeight != laneHeight ||
      old.laneCount != laneCount ||
      old.palette != palette ||
      old.frames != frames ||
      old.rate != rate ||
      old.visibleStart != visibleStart ||
      old.visibleEnd != visibleEnd ||
      old.loopStart != loopStart ||
      old.loopEnd != loopEnd;
}

/// The waveforms, in a layer that a scroll does not paint again.
class _WavesPainter extends CustomPainter {
  const _WavesPainter({
    required this.palette,
    required this.laneHeight,
    required this.frames,
    required this.peaks,
    required this.colors,
    required this.waveformGain,
  });
  final ConsolePalette palette;
  final double laneHeight, frames, waveformGain;
  final List<Color> colors;
  final List<Map<String, dynamic>> peaks;

  @override
  void paint(Canvas canvas, Size size) {
    final wave = Paint()
      ..color = palette.meter
      ..strokeWidth = 1;
    final amp = laneHeight / 2 - AppDesign.spaceSm;
    for (final chunk in peaks) {
      final channels = chunk['channels'];
      final start = chunk['start_frame'];
      final end = chunk['end_frame'];
      if (channels is! List || start is! num || end is! num) {
        continue;
      }
      for (
        var channel = 0;
        channel < math.min(colors.length, channels.length);
        channel++
      ) {
        wave.color = colors[channel];
        final values = channels[channel];
        if (values is! List || values.isEmpty) continue;
        final y =
            _RecorderArrangementState.rulerHeight +
            channel * laneHeight +
            laneHeight / 2;
        // One line from top to bottom for each pair.
        final lines = Float32List(values.length * 4);
        var at = 0;
        for (var i = 0; i < values.length; i++) {
          final pair = values[i];
          if (pair is! List ||
              pair.length != 2 ||
              pair[0] is! num ||
              pair[1] is! num) {
            continue;
          }
          final frame = start + (end - start) * (i + .5) / values.length;
          final x = frame / frames * size.width;
          final top =
              y -
              ((pair[1] as num).toDouble() * waveformGain).clamp(-1, 1) * amp;
          final bottom =
              y -
              ((pair[0] as num).toDouble() * waveformGain).clamp(-1, 1) * amp;
          lines[at++] = x;
          lines[at++] = top;
          lines[at++] = x;
          // A silent or very quiet bucket still needs a visible center line.
          lines[at++] = math.max(bottom, top + 1);
        }
        canvas.drawRawPoints(
          PointMode.lines,
          Float32List.sublistView(lines, 0, at),
          wave,
        );
      }
    }
  }

  @override
  bool shouldRepaint(covariant _WavesPainter old) =>
      old.laneHeight != laneHeight ||
      !listEquals(old.colors, colors) ||
      old.peaks != peaks ||
      old.waveformGain != waveformGain ||
      old.palette != palette ||
      old.frames != frames;
}

class _OverviewPainter extends CustomPainter {
  _OverviewPainter(
    this.p,
    this.peaks,
    this.frames,
    this.laneCount,
    this.waveformGain,
  );
  final ConsolePalette p;
  final List<Map<String, dynamic>> peaks;
  final double frames;
  final int laneCount;
  final double waveformGain;
  @override
  void paint(Canvas c, Size size) {
    c.drawRRect(
      RRect.fromRectAndRadius(Offset.zero & size, AppDesign.cornerRadius),
      Paint()..color = p.well,
    );
    final amp = size.height / 2 - AppDesign.spaceSm;
    final paint = Paint()..color = p.readable(p.meter).withValues(alpha: .55);
    for (final chunk in peaks) {
      final channels = chunk['channels'];
      final start = chunk['start_frame'];
      final end = chunk['end_frame'];
      if (channels is! List ||
          channels.isEmpty ||
          channels.first is! List ||
          start is! num ||
          end is! num) {
        continue;
      }
      for (
        var channel = 0;
        channel < math.min(laneCount, channels.length);
        channel++
      ) {
        if (channels[channel] is! List) continue;
        final values = channels[channel] as List;
        for (var i = 0; i < values.length; i++) {
          final pair = values[i];
          if (pair is! List ||
              pair.length != 2 ||
              pair[0] is! num ||
              pair[1] is! num) {
            continue;
          }
          final x =
              (start + (end - start) * (i + .5) / values.length) /
              frames *
              size.width;
          c.drawLine(
            Offset(
              x,
              size.height / 2 -
                  ((pair[1] as num).toDouble() * waveformGain).clamp(-1, 1) *
                      amp,
            ),
            Offset(
              x,
              size.height / 2 -
                  ((pair[0] as num).toDouble() * waveformGain).clamp(-1, 1) *
                      amp,
            ),
            paint,
          );
        }
      }
    }
  }

  @override
  bool shouldRepaint(covariant _OverviewPainter old) =>
      old.p != p ||
      old.peaks != peaks ||
      old.frames != frames ||
      old.laneCount != laneCount ||
      old.waveformGain != waveformGain;
}

/// The part of the take in view, and the position.
class _OverviewViewPainter extends CustomPainter {
  const _OverviewViewPainter(this.p, this.offset, this.viewport, this.position);
  final ConsolePalette p;
  final double offset, viewport, position;

  @override
  void paint(Canvas c, Size size) {
    final rect = Rect.fromLTWH(
      offset * size.width,
      0,
      viewport * size.width,
      size.height,
    );
    c.drawRect(rect, Paint()..color = p.selectionFill);
    c.drawRect(
      rect.deflate(1),
      Paint()
        ..color = p.selectedLine
        ..style = PaintingStyle.stroke
        ..strokeWidth = 2,
    );
    c.drawLine(
      Offset(position * size.width, 0),
      Offset(position * size.width, size.height),
      Paint()
        ..color = p.accent
        ..strokeWidth = 2,
    );
  }

  @override
  bool shouldRepaint(covariant _OverviewViewPainter old) =>
      old.p != p ||
      old.offset != offset ||
      old.viewport != viewport ||
      old.position != position;
}

/// Track header: colour stripe, number and name. The recorder has no mute or
/// solo for one track, so there are no keys for them.
class _LaneHeader extends StatelessWidget {
  const _LaneHeader({
    required this.palette,
    required this.height,
    required this.index,
    required this.name,
    required this.color,
    required this.selected,
    required this.muted,
    required this.solo,
    required this.silent,
    required this.onMute,
    required this.onSolo,
    required this.onSelect,
  });

  /// Not heard, by its own mute or by the solo of another track.
  final bool muted, solo, silent;

  /// Null where the keys have no room or the recorder has no such choice.
  final VoidCallback? onMute, onSolo;
  final ConsolePalette palette;
  final double height;
  final int index;
  final String? name;
  final Color color;
  final bool selected;
  final void Function(BuildContext lane, String title) onSelect;

  /// The number alone says it all when the name is only the number.
  String? get _ownName =>
      name == null || name!.trim() == 'Channel ${index + 1}' ? null : name;

  static const _stripe = AppDesign.spaceXs + 2;

  @override
  Widget build(BuildContext context) {
    final p = palette;
    final title = ['Track ${index + 1}', ?_ownName].join(', ');
    final tone = silent ? ConsoleTextTone.subtle : ConsoleTextTone.normal;
    void select() => onSelect(context, title);
    Widget state(String letter, Color color) => Padding(
      padding: const EdgeInsets.only(left: AppDesign.spaceXs),
      child: Text(
        letter,
        style: AppDesign.text(color: color, weight: FontWeight.w700),
      ),
    );
    Widget key(
      String letter,
      String name,
      ConsoleKeyTone tone,
      bool on,
      VoidCallback press,
    ) => ConsoleKey(
      label: letter,
      semanticLabel: '$name, $title',
      toggle: true,
      on: on,
      tone: tone,
      width: AppDesign.touchTarget,
      horizontalPadding: 0,
      onPressed: press,
    );
    final header = Semantics(
      button: true,
      selected: selected,
      label: title,
      value: [
        if (muted) 'muted',
        if (solo) 'solo',
        if (silent && !muted) 'not heard',
      ].join(', '),
      excludeSemantics: true,
      onTap: select,
      child: ConsoleFocus(
        onTap: select,
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTap: select,
          child: Container(
            height: height,
            decoration: BoxDecoration(
              color: selected ? p.selected : p.arrangementLane,
              border: Border(top: BorderSide(color: p.line)),
            ),
            child: Row(
              children: [
                SizedBox(
                  width: _stripe,
                  child: ColoredBox(color: color),
                ),
                // The number starts where the text of the rows below starts.
                const SizedBox(width: AppDesign.spaceMd - _stripe),
                if (_ownName case final name?) ...[
                  SizedBox(
                    width: AppDesign.spaceXl - AppDesign.spaceXs,
                    child: ConsoleText(
                      '${index + 1}',
                      role: ConsoleTextRole.minor,
                      tone: ConsoleTextTone.subtle,
                    ),
                  ),
                  Expanded(
                    child: ConsoleText(
                      name,
                      role: ConsoleTextRole.body,
                      tone: tone,
                      weight: FontWeight.w600,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                ] else
                  Expanded(
                    child: ConsoleText(
                      '${index + 1}',
                      role: ConsoleTextRole.body,
                      tone: tone,
                      weight: FontWeight.w600,
                      maxLines: 1,
                    ),
                  ),
                if (onMute != null)
                  const SizedBox(
                    width: AppDesign.touchTarget * 2 + AppDesign.spaceXs,
                  ),
                if (onMute == null && muted) state('M', p.readable(p.mute)),
                if (onSolo == null && solo) state('S', p.soloMark),
                const SizedBox(width: AppDesign.spaceXs),
              ],
            ),
          ),
        ),
      ),
    );
    final mute = onMute, solos = onSolo;
    if (mute == null || solos == null) return header;
    return Stack(
      alignment: Alignment.centerRight,
      children: [
        header,
        Padding(
          padding: const EdgeInsets.only(right: AppDesign.spaceXs),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            spacing: AppDesign.spaceXs,
            children: [
              key('M', 'Mute', ConsoleKeyTone.mute, muted, mute),
              key('S', 'Solo', ConsoleKeyTone.solo, solo, solos),
            ],
          ),
        ),
      ],
    );
  }
}

/// Mute and Solo of one track, where its lane has no room for the keys.
class _TrackMixPanel extends StatelessWidget {
  const _TrackMixPanel({
    required this.title,
    required this.muted,
    required this.solo,
    required this.onMute,
    required this.onSolo,
    required this.onAll,
  });
  final String title;
  final bool muted, solo;
  final VoidCallback onMute, onSolo;

  /// Null while every track is heard.
  final VoidCallback? onAll;

  @override
  Widget build(BuildContext context) => Padding(
    padding: AppDesign.panelPadding,
    child: Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceSm,
      children: [
        ConsoleGroupTitle(title),
        ConsoleKeys(
          fill: true,
          columns: 2,
          children: [
            ConsoleKey(
              label: 'Mute',
              toggle: true,
              on: muted,
              tone: ConsoleKeyTone.mute,
              expand: true,
              onPressed: onMute,
            ),
            ConsoleKey(
              label: 'Solo',
              toggle: true,
              on: solo,
              tone: ConsoleKeyTone.solo,
              expand: true,
              onPressed: onSolo,
            ),
          ],
        ),
        // Keeps its place, so that the keys above stay under the finger.
        ConsoleKey(
          label: 'All on',
          semanticLabel: 'Hear all tracks',
          expand: true,
          unavailableReason: 'All tracks are heard',
          onPressed: onAll,
        ),
      ],
    ),
  );
}

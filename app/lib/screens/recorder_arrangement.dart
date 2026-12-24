import 'dart:math' as math;
import 'dart:typed_data';
import 'dart:ui' show PointMode;

import 'package:material_ui/material_ui.dart';
import 'package:flutter/foundation.dart' show listEquals, mapEquals, setEquals;
import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';

import '../core/plugin_access.dart' show PluginMark;
import '../ui/console.dart';
import 'recorder.dart';
import 'recorder_keys.dart';
import 'recorder_mouse.dart';

/// A shared time axis for all capture channels. No page-owned ticker: the
/// shell's recorder store supplies each new transport and meter snapshot.
class RecorderArrangement extends StatefulWidget {
  const RecorderArrangement({
    super.key,
    required this.store,
    required this.previewTakeId,
    required this.onLoopSelection,
    required this.onPlayPause,
    this.inputChannels = 0,
    this.inputNames = const {},
    this.inputSampleRate,
    this.enlargeWaveforms = false,
    this.fitRequest = 0,
    this.followRequest = 0,
    this.loopStartFrame,
    this.loopEndFrame,
    this.loopOn = true,
    this.onLoopToggle,
    this.onLoopClear,
    this.onEnlarge,
    this.place,
    this.onPlace,
    this.onMarker,
    this.onMarkerMenu,
    this.onMarkerRename,
    this.onMarkerMove,
    this.onUndo,
    this.inUse = true,
    this.plugins = const {},
    this.onPlugins,
    this.offersPlugins = false,
  });

  /// False while another page lies over it, which then has the keys.
  final bool inUse;

  /// The tracks with plugins.
  final Map<int, PluginMark> plugins;

  /// Opens the plugins, of one track where one is given. Null where there are
  /// none.
  final void Function(int? track)? onPlugins;

  /// There are plugins to put on a track.
  final bool offersPlugins;

  /// Null while no part of the take can be marked.
  final void Function(int start, int end, int frames)? onLoopSelection;

  /// Pauses the loaded take or lets it go on. Does nothing at any other time.
  final VoidCallback onPlayPause;
  // Actual selected audio-interface layout before the first take exists.
  final int inputChannels;
  final Map<int, String> inputNames;
  final double? inputSampleRate;
  final bool enlargeWaveforms;
  final int fitRequest, followRequest;
  final int? loopStartFrame, loopEndFrame;

  /// Whether the marked part repeats.
  final bool loopOn;

  /// Null while nothing is marked.
  final Future<void> Function()? onLoopToggle;
  final VoidCallback? onLoopClear;

  /// Switches [enlargeWaveforms].
  final VoidCallback? onEnlarge;

  /// Where a take that is not loaded will play from.
  final int? place;

  /// Changes [place]. Null while the recorder has the position, or there is
  /// none.
  final void Function(int frame)? onPlace;

  /// Adds a marker, at a frame that the recorder is still asked to go to or
  /// where it is. Null while there can be none.
  final void Function([double? at])? onMarker;

  /// Opens the choices for a marker beside its flag, or [at] a place of the
  /// window. Null while there are none.
  final void Function(BuildContext flag, RecorderMarker marker, {Offset? at})?
  onMarkerMenu;
  final void Function(RecorderMarker marker)? onMarkerRename;

  /// Done once [RecorderStore.markersOf] tells the new place, or why not.
  final Future<void> Function(RecorderMarker marker, int frame)? onMarkerMove;

  /// Takes back the last change of the markers or the loop.
  final VoidCallback? onUndo;
  final RecorderStore store;
  final String? previewTakeId;

  /// Of the names beside the tracks. Never narrower than a short name or the
  /// two keys above them.
  static double labelWidth(double width) =>
      (width * .2).clamp(AppDesign.touchTarget * 2 + AppDesign.spaceXl, 220.0);
  @override
  State<RecorderArrangement> createState() => _RecorderArrangementState();
}

class _RecorderArrangementState extends State<RecorderArrangement> {
  /// The shortest part that fills the view, whatever the length of the take.
  static const _leastSeconds = 1.0;
  double _zoom = 1, _maxZoom = 1;

  /// Where the view goes together with a new [_zoom], when both are laid out.
  double? _nextOffset;

  /// The length that [_zoom] belongs to. It grows while a take is recorded.
  double? _zoomFrames;
  bool _trackpadNavigation = false;
  Offset _trackpadFocus = Offset.zero;

  /// Whether the view goes along with what plays or records.
  bool _follow = true;

  /// Where that is, as a share of the timeline, while it moves.
  double? _head;
  Object? _transport;

  /// The part being marked, as shares of the timeline. Only the lines of the
  /// timeline are painted again while it is dragged.
  final _marking = ValueNotifier<(double, double)?>(null);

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

  /// Solo for this track and for no other one.
  void _onlyTrack(int track) {
    if (!mounted) return;
    final take = widget.previewTakeId;
    if (take == null || !_canMix || !widget.store.connected) return;
    _changeMix(() {
      if (_mixed(true).isNotEmpty) {
        _mixTaps.add((take: take, track: null, solo: true, on: false));
      }
      _mixTaps.add((take: take, track: track, solo: true, on: true));
      if (_mixed(false).contains(track)) {
        _mixTaps.add((take: take, track: track, solo: false, on: false));
      }
    });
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

  /// Where the user wants the take to play, until the recorder is there.
  double? _seekTo;
  Object? _seekTake;
  bool _seeking = false;

  /// Taps and keys come faster than the recorder answers: only the last place
  /// counts.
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

  /// What the keys act on, as drawn last.
  double _frames = 1, _rate = 1, _current = 0, _laneHeight = laneMax;
  int _laneCount = 0;
  bool _canSeek = false;

  void _onKey(RecorderAction action, {required bool fine}) {
    switch (action) {
      case RecorderAction.playPause:
        widget.onPlayPause();
      case RecorderAction.back:
        _step(fine ? -1 : -5);
      case RecorderAction.forward:
        _step(fine ? 1 : 5);
      case RecorderAction.start:
        _seekEnd(false);
      case RecorderAction.end:
        _seekEnd(true);
      case RecorderAction.zoomIn:
        _setZoom(_zoom * 1.5);
      case RecorderAction.zoomOut:
        _setZoom(_zoom / 1.5);
      case RecorderAction.zoomFit:
        _zoomFit();
      case RecorderAction.follow:
        setState(() => _follow = !_follow);
        if (_follow) _reveal(_current);
      case RecorderAction.loop:
        widget.onLoopToggle?.call();
      case RecorderAction.trackUp:
        _selectLane(-1);
      case RecorderAction.trackDown:
        _selectLane(1);
      case RecorderAction.mute || RecorderAction.solo:
        final lane = _selectedLane;
        if (lane == null || lane >= _laneCount) return;
        _showLane(lane);
        _mixTrack(lane, solo: action == RecorderAction.solo);
      case RecorderAction.marker:
        widget.onMarker?.call(_seekTo);
      case RecorderAction.previousMarker:
        _toMarker(next: false);
      case RecorderAction.nextMarker:
        _toMarker(next: true);
      case RecorderAction.plugins:
        widget.onPlugins?.call(_selectedLane);
      case RecorderAction.undo:
        widget.onUndo?.call();
      case RecorderAction.redo:
    }
  }

  void _toMarker({required bool next}) {
    final to = markerBeside(
      widget.store.markersOf(widget.previewTakeId),
      _seekTo ?? _current,
      _rate,
      next: next,
    );
    if (to != null) _goTo(to.frame.toDouble());
  }

  /// The first time it takes the first track in view.
  void _selectLane(int by) {
    if (_laneCount == 0 || !_vertical.hasClients) return;
    final lane = switch (_selectedLane) {
      final now? when now < _laneCount => now + by,
      _ => (_vertical.offset / _laneHeight).ceil(),
    }.clamp(0, _laneCount - 1);
    setState(() => _selectedLane = lane);
    _showLane(lane);
  }

  void _showLane(int lane) {
    if (!_vertical.hasClients) return;
    // The ruler lies over the top of the tracks.
    final area = _vertical.position.viewportDimension - rulerHeight;
    final top = lane * _laneHeight;
    final to = math.max(
      math.min(_vertical.offset, top),
      math.min(top, top + _laneHeight - area),
    );
    if (to != _vertical.offset) {
      _vertical.jumpTo(to.clamp(0.0, _vertical.position.maxScrollExtent));
    }
  }

  void _step(double seconds) => _seek((_seekTo ?? _current) + seconds * _rate);

  (int, int)? get _marked =>
      switch ((widget.loopStartFrame, widget.loopEndFrame)) {
        (final start?, final end?) => (start, end),
        _ => null,
      };

  /// The part that repeats.
  (int, int)? get _loop => widget.loopOn ? _marked : null;

  /// Goes to a place that was pointed at. One beside the part that repeats
  /// leaves that part, which stays marked.
  Future<void> _goTo(double at) async {
    if (!_canSeek || !widget.store.connected || !widget.store.canOperate) {
      return;
    }
    if (_loop case (final start, final end) when at < start || at >= end) {
      await widget.onLoopToggle?.call();
      if (mounted) _seek(at, free: true);
      return;
    }
    _seek(at);
  }

  /// [at] is a frame of the take. With a loop everything beside it plays from
  /// its start, unless the loop was just left: [free].
  void _seek(double at, {bool free = false}) {
    if (!_canSeek || !widget.store.connected || !widget.store.canOperate) {
      return;
    }
    final frames = _frames;
    var to = at.clamp(0.0, frames);
    if (_loop case (final start, final end)
        when !free && (to < start || to >= end)) {
      to = start.toDouble();
    }
    if (widget.onPlace case final onPlace?) {
      // The next key can come before this is drawn.
      _current = to;
      _follow = true;
      onPlace(to.round());
      _reveal(to);
      return;
    }
    setState(() {
      _seekTo = to;
      _seekTake = widget.store.state['selected_take_id'];
      _follow = true;
    });
    _reveal(to);
    _sendSeek();
  }

  /// Brings frame [at] into view.
  void _reveal(double at) {
    if (!_horizontal.hasClients) return;
    final x = at / _frames * _view * _zoom;
    if (x < _offset || x > _offset + _view) _place(_zoom, x - _view / 2);
  }

  /// The frame at the left and the number of frames in view before
  /// [_zoomFit], until the user zooms on.
  (double, double)? _beforeFit;

  /// Shows the marked part, or the whole take. Once more goes back.
  void _zoomFit() {
    if (!_horizontal.hasClients) return;
    void show(double from, double length) {
      final zoom = (_frames / length).clamp(1.0, _maxZoom);
      _place(zoom, from / _frames * _view * zoom);
    }

    if (_beforeFit case (final from, final length)) {
      _beforeFit = null;
      show(from, length);
      return;
    }
    _beforeFit = (_offset / (_view * _zoom) * _frames, _frames / _zoom);
    if (_marked case (final start, final end)) {
      // A little of what is around it.
      final beside = (end - start) / 20;
      show(start - beside, end - start + beside * 2);
    } else {
      show(0, _frames);
    }
  }

  void _showWhole() {
    _beforeFit = null;
    if (_horizontal.hasClients) _place(1, 0);
  }

  void _zoomToLoop() {
    _beforeFit = null;
    _zoomFit();
  }

  /// Home and End. The end of a loop is its last second, which leads on to its
  /// start.
  void _seekEnd(bool last) {
    _seek(switch (_loop) {
      _ when !last => 0,
      (final start, final end) => math.max(start.toDouble(), end - _rate),
      null => _frames,
    });
  }

  /// The markers in view, as drawn last.
  List<_Flag> _flags = const [];
  final _flagPlaces = <String, GlobalKey>{};
  final _nameWidths = <String, double>{};

  void _readMarkers() {
    if (widget.previewTakeId case final take?) widget.store.readMarkers(take);
  }

  double _nameWidth(String name) => _nameWidths[name] ??= () {
    final text = _FlagsPainter.text(name, null)..layout();
    final width = text.width;
    text.dispose();
    return width;
  }();

  /// The flags between [offset] and [offset] + [view], with [pixels] for each
  /// frame. A name ends before the next flag, and is left out when it has
  /// hardly any room.
  List<_Flag> _flagsIn(double pixels, double offset, double view) {
    var markers = widget.store.markersOf(widget.previewTakeId);
    if (_moved case final moved?) {
      markers = [
        for (final marker in markers) marker.id == moved.id ? moved : marker,
      ]..sort((a, b) => a.frame.compareTo(b.frame));
    }
    final flags = <_Flag>[];
    for (final (i, marker) in markers.indexed) {
      final x = marker.frame * pixels - offset;
      if (x > view) break;
      final room = i + 1 < markers.length
          ? (markers[i + 1].frame - marker.frame) * pixels - AppDesign.spaceXs
          : double.infinity;
      final name = marker.label.isEmpty ? '${i + 1}' : marker.label;
      final wanted = _nameWidth(name) + AppDesign.spaceXs * 3;
      final width = room >= wanted
          ? wanted
          : room >= AppDesign.space2xl
          ? room
          : 0.0;
      if (x + width < 0) continue;
      flags.add((marker: marker, name: name, x: x, width: width));
    }
    return flags;
  }

  /// The flag at a place of the view, up to [reach] beside its line.
  _Flag? _flagAt(Offset at, double reach) {
    if (_flags.isEmpty || at.dy > rulerHeight) return null;
    final x = at.dx;
    double away(_Flag flag) => (x - flag.x).abs();
    _Flag? nearest;
    for (final flag in _flags) {
      if (x >= flag.x && x <= flag.x + flag.width) return flag;
      if (away(flag) <= reach &&
          (nearest == null || away(flag) < away(nearest))) {
        nearest = flag;
      }
    }
    return nearest;
  }

  void _openFlag(_Flag flag, {Offset? at}) {
    final place = _flagPlaces[flag.marker.id]?.currentContext;
    if (place != null) widget.onMarkerMenu?.call(place, flag.marker, at: at);
  }

  /// What the mouse drags, until its button is let go: from where, and how far
  /// beside the middle of it.
  RecorderGrip _grip = RecorderGrip.none;
  Offset _gripFrom = Offset.zero, _gripLast = Offset.zero;
  double _gripBeside = 0;

  /// The marker that is dragged, at its new place until the recorder has it.
  RecorderMarker? _moved;

  /// Where the position is dragged to.
  double? _scrubTo;

  /// The last click, for a second one.
  (DateTime, Offset)? _clicked;

  double get _framePixels => _view * _zoom / _frames;
  double _frameAt(double x) =>
      ((_offset + x) / _framePixels).clamp(0.0, _frames);
  double _xOf(num frame) => frame * _framePixels - _offset;

  /// The frame at [x], or a marker or an end near it. Shift leaves it free.
  double _snapped(double x) {
    final frame = _frameAt(x);
    if (HardwareKeyboard.instance.isShiftPressed) return frame;
    var best = AppDesign.spaceSm / _framePixels, to = frame;
    for (final place in [
      0.0,
      _frames,
      if (_grip != RecorderGrip.position) _current,
      if (_grip == RecorderGrip.marker || _grip == RecorderGrip.position)
        if (_marked case (final start, final end)) ...[start, end],
      for (final marker in widget.store.markersOf(widget.previewTakeId))
        if (marker.id != _moved?.id) marker.frame,
    ]) {
      if ((place - frame).abs() < best) {
        best = (place - frame).abs();
        to = place.toDouble();
      }
    }
    return to;
  }

  RecorderGrip _gripAt(Offset at) {
    if (!_horizontal.hasClients) return RecorderGrip.none;
    bool near(num frame) => (_xOf(frame) - at.dx).abs() <= AppDesign.spaceSm;
    final ruler = at.dy < rulerHeight;
    final tags = ruler && at.dy >= rulerHeight - _FlagsPainter._height;
    if (tags && widget.onMarkerMove != null && _flagAt(at, 2) != null) {
      return RecorderGrip.marker;
    }
    if (ruler && !tags && _canSeek && near(_current)) {
      return RecorderGrip.position;
    }
    if (widget.onLoopSelection == null) return RecorderGrip.none;
    // One that does not repeat is only on the ruler.
    if (_marked case (final start, final end) when ruler || widget.loopOn) {
      if (near(end)) return RecorderGrip.loopEnd;
      if (near(start)) return RecorderGrip.loopStart;
    }
    return RecorderGrip.mark;
  }

  void _dragStart(RecorderGrip grip, Offset at) {
    _grip = grip;
    _gripFrom = _gripLast = at;
    _gripBeside = 0;
    switch (grip) {
      case RecorderGrip.none:
        break;
      case RecorderGrip.mark:
        final share = _snapped(at.dx) / _frames;
        _marking.value = (share, share);
      case RecorderGrip.loopStart || RecorderGrip.loopEnd:
        final (start, end) = _marked!;
        final (stays, moves) = grip == RecorderGrip.loopEnd
            ? (start, end)
            : (end, start);
        _gripBeside = at.dx - _xOf(moves);
        _marking.value = (stays / _frames, moves / _frames);
      case RecorderGrip.position:
        _gripBeside = at.dx - _xOf(_current);
      case RecorderGrip.marker:
        final flag = _flagAt(at, 2);
        _moved = flag?.marker;
        _gripBeside = flag == null ? 0 : at.dx - flag.x;
    }
  }

  void _dragMove(Offset at) {
    _gripLast = at;
    if (_grip == RecorderGrip.none) return;
    // A drag out of the view takes the view along.
    final out = at.dx < 0 ? at.dx : math.max(0.0, at.dx - _view);
    if (out != 0) {
      _free();
      _scrollBy(_horizontal, out.clamp(-_view / 8, _view / 8));
    }
    final frame = _snapped(at.dx.clamp(0.0, _view) - _gripBeside);
    switch (_grip) {
      case RecorderGrip.none:
        break;
      case RecorderGrip.mark || RecorderGrip.loopStart || RecorderGrip.loopEnd:
        if (_marking.value case (final from, _)) {
          _marking.value = (from, frame / _frames);
        }
      case RecorderGrip.position:
        setState(
          () => _scrubTo = switch (_loop) {
            (final start, final end) => frame.clamp(
              start.toDouble(),
              math.max(start, end - 1).toDouble(),
            ),
            null => frame,
          },
        );
      case RecorderGrip.marker:
        if (_moved case final marker?) {
          setState(
            () => _moved = RecorderMarker(
              id: marker.id,
              // The host has no place after the last frame.
              frame: math.min(frame.round(), _frames.round() - 1),
              label: marker.label,
            ),
          );
        }
    }
  }

  Future<void> _dragEnd() async {
    final grip = _grip;
    _grip = RecorderGrip.none;
    final still = (_gripLast.dx - _gripFrom.dx).abs() < AppDesign.spaceSm;
    switch (grip) {
      case RecorderGrip.none:
        if (still) _click(_gripFrom);
      case RecorderGrip.mark:
        if (!_markRange(_view * _zoom, _frames, AppDesign.spaceSm)) {
          _click(_gripFrom);
        }
      case RecorderGrip.loopStart || RecorderGrip.loopEnd:
        if (still) {
          _marking.value = null;
          _click(_gripFrom);
        } else {
          _markRange(_view * _zoom, _frames, AppDesign.spaceSm);
        }
      case RecorderGrip.position:
        final to = _scrubTo;
        setState(() => _scrubTo = null);
        if (to != null && !still) _seek(to);
      case RecorderGrip.marker:
        final marker = _moved;
        if (marker == null) return;
        if (still) {
          setState(() => _moved = null);
          _click(_gripFrom);
          return;
        }
        await widget.onMarkerMove?.call(marker, marker.frame);
        if (mounted && identical(_moved, marker)) {
          setState(() => _moved = null);
        }
    }
  }

  /// With Shift the marked part goes on to there.
  void _click(Offset at) {
    if (!_horizontal.hasClients) return;
    final flag = _flagAt(at, AppDesign.spaceSm);
    final frame = flag?.marker.frame.toDouble() ?? _frameAt(at.dx);
    if (HardwareKeyboard.instance.isShiftPressed) {
      _clicked = null;
      final to = _snapped(at.dx).round();
      final (start, end) = _marked ?? (_current.round(), _current.round());
      final (from, until) = (to - start).abs() < (to - end).abs()
          ? (to, end)
          : (start, to);
      if (from != until) {
        widget.onLoopSelection?.call(
          math.min(from, until),
          math.max(from, until),
          _frames.round(),
        );
      }
      return;
    }
    final now = DateTime.now();
    final again = switch (_clicked) {
      (final time, final place) =>
        now.difference(time) < recorderDoubleClick &&
            (at - place).distance < AppDesign.spaceSm,
      null => false,
    };
    _clicked = again ? null : (now, at);
    if (again) {
      flag == null
          ? _loopSection(frame)
          : widget.onMarkerRename?.call(flag.marker);
      return;
    }
    if (_laneAt(at) case final lane?) setState(() => _selectedLane = lane);
    _goTo(frame);
  }

  int? _laneAt(Offset at) {
    if (at.dy < rulerHeight || !_vertical.hasClients) return null;
    final lane = (at.dy - rulerHeight + _vertical.offset) ~/ _laneHeight;
    return lane < _laneCount ? lane : null;
  }

  /// Marks from the marker before [frame] to the one after it.
  void _loopSection(double frame) {
    final markers = widget.store.markersOf(widget.previewTakeId);
    if (markers.isEmpty) return;
    var start = 0, end = _frames.round();
    for (final marker in markers) {
      if (marker.frame <= frame) {
        start = marker.frame;
      } else {
        end = marker.frame;
        break;
      }
    }
    if (start < end) widget.onLoopSelection?.call(start, end, _frames.round());
  }

  void _openMenu(List<ConsoleMoreAction> actions, Offset at) {
    if (actions.isNotEmpty) showConsoleMore(context, actions, at: at);
  }

  /// The choices for a place of the tracks, which is at [global] in the window.
  void _tracksMenu(Offset at, Offset global) {
    if (!_horizontal.hasClients) return;
    _clicked = null;
    if (_flagAt(at, AppDesign.spaceSm) case final flag?
        when widget.onMarkerMenu != null) {
      _openFlag(flag, at: global);
      return;
    }
    final recording = widget.store.state['transport'] == 'recording';
    final playing = widget.store.state['transport'] == 'playing';
    final frame = _snapped(at.dx);
    final lane = _canMix || _offersPlugins ? _laneAt(at) : null;
    if (lane != null) setState(() => _selectedLane = lane);
    final marker = widget.onMarker;
    _openMenu([
      if (_canSeek && widget.onPlace == null)
        ConsoleMoreAction('Play from here', Icons.play_arrow, (_) async {
          await _goTo(frame);
          if (mounted && !playing) widget.onPlayPause();
        }),
      if (marker != null)
        ConsoleMoreAction(
          recording ? 'Add marker' : 'Add marker here',
          Icons.outlined_flag,
          (_) => recording ? marker() : marker(frame),
          keys: recording ? 'K' : null,
        ),
      if (widget.onLoopSelection != null &&
          widget.store.markersOf(widget.previewTakeId).isNotEmpty)
        ConsoleMoreAction(
          'Loop section',
          Icons.repeat,
          (_) => _loopSection(frame),
        ),
      if (_marked != null) ...[
        if (widget.onLoopToggle case final toggle?)
          ConsoleMoreAction(
            'Repeat loop',
            Icons.repeat,
            (_) => toggle(),
            on: widget.loopOn,
            keys: 'L',
            apart: true,
          ),
        if (widget.onLoopClear case final clear?)
          ConsoleMoreAction('Clear loop', Icons.clear, (_) => clear()),
      ],
      if (lane != null) ..._laneActions(lane, apart: true),
      ..._viewActions(recording),
    ], global);
  }

  /// Before there is a plugin on this computer only the menu of the page tells
  /// of them.
  bool get _offersPlugins => widget.onPlugins != null && widget.offersPlugins;

  List<ConsoleMoreAction> _laneActions(int lane, {bool apart = false}) => [
    if (_canMix) ..._mixActions(lane, apart: apart),
    if (_offersPlugins)
      ConsoleMoreAction(
        'Plugins on track ${lane + 1}',
        Icons.extension_outlined,
        (_) => widget.onPlugins?.call(lane),
        keys: 'P',
        apart: apart && !_canMix,
      ),
  ];

  List<ConsoleMoreAction> _mixActions(int lane, {required bool apart}) => [
    ConsoleMoreAction(
      'Mute track ${lane + 1}',
      Icons.volume_off_outlined,
      (_) => _mixTrack(lane, solo: false),
      on: _mixed(false).contains(lane),
      keys: 'M',
      apart: apart,
    ),
    ConsoleMoreAction(
      'Solo track ${lane + 1}',
      Icons.headphones,
      (_) => _mixTrack(lane, solo: true),
      on: _mixed(true).contains(lane),
      keys: 'S',
    ),
  ];

  List<ConsoleMoreAction> _viewActions(bool recording) {
    final whole = _zoom > 1, part = _marked != null;
    return [
      if (part)
        ConsoleMoreAction(
          'Zoom to loop',
          Icons.zoom_in,
          (_) => _zoomToLoop(),
          keys: 'Z',
          apart: true,
        ),
      if (whole)
        ConsoleMoreAction(
          'Show whole take',
          Icons.fit_screen_outlined,
          (_) => _showWhole(),
          keys: part ? null : 'Z',
          apart: !part,
        ),
      if (_head != null)
        ConsoleMoreAction(
          recording ? 'Follow recording' : 'Follow playback',
          Icons.keyboard_tab,
          (_) => _onKey(RecorderAction.follow, fine: false),
          on: _follow,
          keys: 'F',
          apart: !part && !whole,
        ),
    ];
  }

  void _overviewMenu(Offset global) => _openMenu([
    ..._viewActions(widget.store.state['transport'] == 'recording'),
    if (widget.onEnlarge case final enlarge?)
      ConsoleMoreAction(
        'Enlarge quiet waveforms',
        Icons.graphic_eq,
        (_) => enlarge(),
        on: widget.enlargeWaveforms,
      ),
  ], global);

  /// The choices for a track, beside its name or [at] a place of the window.
  void _laneMenu(BuildContext anchor, int lane, [Offset? at]) {
    final mixed = _mixed(false).isNotEmpty || _mixed(true).isNotEmpty;
    setState(() => _selectedLane = lane);
    showConsoleMore(anchor, [
      if (_canMix) ...[
        ..._mixActions(lane, apart: false),
        ConsoleMoreAction(
          'Only this track',
          Icons.filter_1,
          (_) => _onlyTrack(lane),
        ),
        if (mixed)
          ConsoleMoreAction(
            'Hear all tracks',
            Icons.volume_up_outlined,
            (_) => _hearAll(),
          ),
      ],
      if (_offersPlugins)
        ConsoleMoreAction(
          'Plugins',
          Icons.extension_outlined,
          (_) => widget.onPlugins?.call(lane),
          keys: 'P',
          apart: _canMix,
        ),
    ], at: at);
  }

  Widget? _flagKeys;
  (List<_Flag>, bool, bool)? _flagKeysOf;

  /// The flags for the keyboard and for a screen reader. Clicks go through to
  /// the tracks, which know where the flags are.
  Widget _flagButtons({required bool seek, required bool menu}) {
    if ((_flagKeys, _flagKeysOf)
        case (final known?, (final flags, final s, final m))
        when s == seek && m == menu && listEquals(flags, _flags)) {
      return known;
    }
    _flagKeysOf = (_flags, seek, menu);
    return _flagKeys = Stack(
      children: [
        for (final flag in _flags)
          Positioned(
            key: ValueKey(flag.marker.id),
            left: math.max(0, flag.x),
            width: math.max(
              AppDesign.spaceSm,
              flag.width + math.min(0, flag.x),
            ),
            top: 0,
            bottom: 0,
            child: Semantics(
              key: _flagPlaces.putIfAbsent(flag.marker.id, GlobalKey.new),
              button: true,
              enabled: seek || menu,
              label: 'Marker ${flag.name}',
              onTap: seek ? () => _goTo(flag.marker.frame.toDouble()) : null,
              onLongPress: menu ? () => _openFlag(flag) : null,
              child: ConsoleFocus(
                onTap: seek ? () => _goTo(flag.marker.frame.toDouble()) : null,
                onHold: menu ? () => _openFlag(flag) : null,
                child: const SizedBox.expand(),
              ),
            ),
          ),
      ],
    );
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

  /// Where two fingers started, and what is held there: none while the view
  /// follows, which holds the position instead.
  double _pinchX = 0;
  double? _pinchAnchor;

  double get _view => _horizontal.position.viewportDimension;
  double get _offset => _nextOffset ?? _horizontal.offset;

  /// Shows the tracks at [zoom] from [offset] on, both in the same frame.
  void _place(double zoom, double offset) {
    final next = zoom.clamp(1.0, _maxZoom);
    final to = offset.clamp(0.0, _view * (next - 1));
    if (next == _zoom && _nextOffset == null) {
      if (to != _horizontal.offset) _horizontal.jumpTo(to);
      return;
    }
    // A view that still glides stops here.
    if (_horizontal.position.isScrollingNotifier.value) {
      _horizontal.jumpTo(_horizontal.offset);
    }
    setState(() {
      _zoom = next;
      _nextOffset = to;
    });
  }

  /// Before the tracks are laid out in [view] pixels.
  void _takePlace(double view) {
    final next = _nextOffset;
    _nextOffset = null;
    if (next == null || !_horizontal.hasClients) return;
    final position = _horizontal.position;
    final end = math.max(view, view * _zoom) - view;
    if (view == position.viewportDimension && end == position.maxScrollExtent) {
      // Nothing gets another size, so nothing would be drawn again.
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted || !_horizontal.hasClients || _nextOffset != null) return;
        _horizontal.jumpTo(
          next.clamp(0.0, _horizontal.position.maxScrollExtent),
        );
      });
    } else {
      position.correctPixels(next.clamp(0.0, end));
    }
  }

  /// The user looks at another place.
  void _free() {
    if (!_follow || !_horizontal.hasClients || _view * (_zoom - 1) < 1) return;
    setState(() => _follow = false);
  }

  /// Follows from the start of each playback and recording on.
  void _onTransport() {
    final now = widget.store.state['transport'];
    if (now == _transport) return;
    _transport = now;
    if (!_follow && (now == 'playing' || now == 'recording')) {
      setState(() => _follow = true);
    }
  }

  void _startNavigation(double x) {
    _beforeFit = null;
    _pinchZoom = _zoom;
    _pinchX = x;
    _pinchAnchor = _follow && _head != null
        ? null
        : (_offset + x) / (_view * _zoom);
  }

  /// Two fingers that started at [_pinchX] are at [x] now.
  void _navigate(double scale, double x, {bool sideways = true}) {
    if (sideways &&
        _pinchAnchor == null &&
        (x - _pinchX).abs() > kPanSlop &&
        (scale - 1).abs() < .1) {
      _free();
    }
    if (_follow && _head != null) {
      _setZoom(_pinchZoom * scale);
      return;
    }
    if (_pinchAnchor == null) {
      _pinchZoom = _zoom / scale;
      _pinchAnchor = (_offset + x) / (_view * _zoom);
    }
    final zoom = (_pinchZoom * scale).clamp(1.0, _maxZoom);
    _place(zoom, _pinchAnchor! * _view * zoom - x);
  }

  void _startPinch() {
    if (_touches.length != 2 || !_horizontal.hasClients) return;
    final points = _touches.values.toList();
    _pinchSpan = math.max(1, (points[0] - points[1]).distance);
    _startNavigation((points[0].dx + points[1].dx) / 2);
    setState(() {
      _touchNavigation = true;
      _marking.value = null;
    });
  }

  void _movePinch() {
    if (!_touchNavigation || _touches.length != 2) return;
    final points = _touches.values.toList();
    _navigate(
      (points[0] - points[1]).distance / _pinchSpan,
      (points[0].dx + points[1].dx) / 2,
    );
  }

  /// What was dragged over becomes the marked part. False for less than
  /// [least] pixels, which was no drag.
  bool _markRange(double width, double frames, double least) {
    final marked = _marking.value;
    _marking.value = null;
    if (marked == null) return true;
    final (a, b) = marked;
    if ((a - b).abs() * width < least) return false;
    final start = (math.min(a, b) * frames).round();
    final end = (math.max(a, b) * frames).round();
    if (start < end) widget.onLoopSelection?.call(start, end, frames.round());
    return true;
  }

  void _releaseTouch(int pointer) {
    _touches.remove(pointer);
    if (_touches.length == 2) _startPinch();
    if (_touches.isEmpty && mounted) setState(() {});
  }

  late final RecorderKeys _keys;

  @override
  void initState() {
    super.initState();
    _keys = RecorderKeys(
      // Not under a menu or a dialog.
      allowed: () =>
          mounted &&
          widget.inUse &&
          ModalRoute.of(context)?.isCurrent != false,
      onAction: _onKey,
    );
    _horizontal.addListener(_onScroll);
    widget.store
      ..addListener(_sendMix)
      ..addListener(_sendSeek)
      ..addListener(_onTransport)
      ..addListener(_readMarkers);
    _transport = widget.store.state['transport'];
    _readMarkers();
  }

  @override
  void didUpdateWidget(covariant RecorderArrangement oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (!identical(oldWidget.store, widget.store)) {
      oldWidget.store
        ..removeListener(_sendMix)
        ..removeListener(_sendSeek)
        ..removeListener(_onTransport)
        ..removeListener(_readMarkers);
      widget.store
        ..addListener(_sendMix)
        ..addListener(_sendSeek)
        ..addListener(_onTransport)
        ..addListener(_readMarkers);
      _transport = widget.store.state['transport'];
      _seekTo = null;
      _mixTaps.clear();
    }
    if (oldWidget.fitRequest != widget.fitRequest) {
      _zoom = 1;
      _nextOffset = 0;
      _beforeFit = null;
    }
    if (oldWidget.followRequest != widget.followRequest) {
      _follow = true;
    }
    if (oldWidget.loopStartFrame != widget.loopStartFrame ||
        oldWidget.loopEndFrame != widget.loopEndFrame ||
        widget.onLoopSelection == null) {
      _marking.value = null;
    }
    if (oldWidget.previewTakeId != widget.previewTakeId) {
      _peaks = [];
      _overviewPeaks = [];
      _overviewKey = null;
      _peakError = null;
      _requestKey = null;
      _desiredKey = null;
      _seekTo = null;
      _grip = RecorderGrip.none;
      _moved = null;
      _scrubTo = null;
      _clicked = null;
      _flagPlaces.clear();
      _flagKeys = null;
      _nameWidths.clear();
      _readMarkers();
      _selectedLane = null;
      _marking.value = null;
      _follow = true;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted) return;
        if (_vertical.hasClients) _vertical.jumpTo(0);
        if (_horizontal.hasClients) _horizontal.jumpTo(0);
      });
      _touches.clear();
      _touchNavigation = false;
      _trackpadNavigation = false;
      _zoom = 1;
      _zoomFrames = null;
      _nextOffset = null;
      _beforeFit = null;
    }
  }

  void _onScroll() {
    if (mounted) setState(() {});
  }

  /// Keeps what is at [focusX] in the view, or in the middle of it. A position
  /// that the view follows stays where it is instead.
  void _setZoom(double value, {double? focusX}) {
    _beforeFit = null;
    final next = value.clamp(1.0, _maxZoom);
    if (next == _zoom || !_horizontal.hasClients) return;
    var focus = focusX ?? _view / 2;
    var at = (_offset + focus) / _zoom;
    if (_head case final head? when _follow) {
      at = head * _view;
      final x = at * _zoom - _offset;
      focus = x >= 0 && x <= _view ? x : _view / 2;
    }
    _place(next, at * next - focus);
  }

  /// Hears the wheel over [child]. Only [overTimes] a zoom keeps the time under
  /// the pointer.
  Widget _wheelSurface(Widget child, {bool overTimes = false}) => Listener(
    behavior: HitTestBehavior.opaque,
    onPointerSignal: (event) => _wheel(event, overTimes: overTimes),
    child: child,
  );

  void _wheel(PointerSignalEvent event, {required bool overTimes}) {
    if (!_horizontal.hasClients) return;
    final keys = HardwareKeyboard.instance;
    final scroll = event is PointerScrollEvent
        ? event.scrollDelta
        : Offset.zero;
    final delta = scroll.dy != 0 ? scroll.dy : scroll.dx;
    // A browser tells Ctrl with the wheel, and a pinch, as a scale.
    final scale = event is PointerScaleEvent
        ? event.scale
        : keys.isControlPressed || keys.isMetaPressed
        ? math.exp((-delta * .004).clamp(-1.0, 1.0))
        : null;
    if (scale != null) {
      if (scale == 1) return;
      GestureBinding.instance.pointerSignalResolver.register(
        event,
        (_) => _setZoom(
          _zoom * scale,
          focusX: overTimes
              ? event.localPosition.dx - _horizontal.offset
              : null,
        ),
      );
      return;
    }
    if (event is! PointerScrollEvent) return;
    final sideways =
        keys.isShiftPressed || scroll.dx.abs() > math.max(2, scroll.dy.abs());
    // Without this a browser moves a trackpad along one axis at a time.
    final both = event.kind == PointerDeviceKind.trackpad;
    if (!both && !keys.isShiftPressed) {
      if (sideways) _free();
      return;
    }
    GestureBinding.instance.pointerSignalResolver.register(event, (_) {
      if (sideways) _free();
      // A swipe up or down is never quite straight.
      if (!_follow || _head == null) {
        _scrollBy(_horizontal, both ? scroll.dx : delta);
      }
      if (both) _scrollBy(_vertical, scroll.dy);
    });
  }

  static void _scrollBy(ScrollController scroll, double delta) {
    if (!scroll.hasClients || delta == 0) return;
    scroll.jumpTo(
      (scroll.offset + delta).clamp(0.0, scroll.position.maxScrollExtent),
    );
  }

  void _trackpadStart(PointerPanZoomStartEvent event) {
    if (!_horizontal.hasClients) return;
    _trackpadFocus = event.localPosition;
    _startNavigation(_trackpadFocus.dx);
    setState(() => _trackpadNavigation = true);
  }

  void _trackpadUpdate(PointerPanZoomUpdateEvent event) {
    if (!_trackpadNavigation || !_horizontal.hasClients) return;
    _scrollBy(_vertical, -event.panDelta.dy);
    _navigate(
      event.scale,
      _trackpadFocus.dx + event.pan.dx,
      sideways: event.pan.dx.abs() > event.pan.dy.abs(),
    );
  }

  @override
  void dispose() {
    _keys.dispose();
    widget.store
      ..removeListener(_sendMix)
      ..removeListener(_sendSeek)
      ..removeListener(_onTransport)
      ..removeListener(_readMarkers);
    _mixShown.dispose();
    _marking.dispose();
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
    final visibleEnd = ((offset + viewport) / width * frames).ceil();
    // Half a view in one piece, so that scrolling asks for few new ones and
    // finds the others again.
    final piece = (viewport / 2 / width * frames).ceil().clamp(
      1,
      _longest(frames / width, rate),
    );
    final grid = live ? refreshFrames : piece;
    final start = visibleStart ~/ grid * grid;
    final published = live
        ? takeFrames ~/ refreshFrames * refreshFrames
        : takeFrames;
    final end = (live ? visibleEnd : (visibleEnd / piece).ceil() * piece).clamp(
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
      (_) => _loadPeaks(
        key,
        id,
        start,
        end,
        frames / width,
        rate,
        live: live,
        piece: live ? null : piece,
      ),
    );
  }

  /// The most frames to ask for at once. The host reads a narrow range from the
  /// audio itself, and gives at most 2048 steps.
  static int _longest(double framesPerStep, double rate) =>
      framesPerStep < rate / 40
      ? 1000000
      : math.max(1000000, (2048 * framesPerStep).floor());

  /// The peaks between two frames. The host reads a narrow range from the
  /// audio itself, so that one is asked for in parts.
  Future<List<Map<String, dynamic>>> _fetch(
    String id,
    int start,
    int end,
    double framesPerBucket,
    double rate, {
    int? piece,
  }) async {
    final most = piece ?? _longest(framesPerBucket, rate);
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

  /// How often a waveform is asked for that does not come.
  static const _peaksTries = 4;

  Future<void> _loadPeaks(
    String key,
    String id,
    int start,
    int end,
    double framesPerPixel,
    double rate, {
    required bool live,
    int? piece,
    int failures = 0,
  }) async {
    _loadingPeaks = true;
    var again = false;
    try {
      final chunks = await _fetch(
        id,
        start,
        end,
        framesPerPixel,
        rate,
        piece: piece,
      );
      failures = 0;
      if (mounted &&
          (_desiredKey == key || live && widget.previewTakeId == id)) {
        again = !live && _unfinished(chunks);
        setState(() {
          _peaks = chunks;
          _peakError = null;
        });
      }
    } catch (_) {
      // Another device may keep the disk of the recorder busy.
      again = !live && ++failures < _peaksTries;
      if (!again && mounted && _desiredKey == key) {
        setState(() {
          _peaks = [];
          _peakError = live
              ? 'No waveforms right now. The recording continues.'
              : 'The waveforms of this take could not be read.';
        });
      }
    } finally {
      _loadingPeaks = false;
      if (mounted && _desiredKey != key) setState(() {});
    }
    if (!again) return;
    await Future<void>.delayed(_peaksPause);
    if (mounted && _requestKey == key && _desiredKey == key && !_loadingPeaks) {
      await _loadPeaks(
        key,
        id,
        start,
        end,
        framesPerPixel,
        rate,
        live: live,
        piece: piece,
        failures: failures,
      );
    }
  }

  void _requestOverview(String? id, int frames, double rate) {
    final key = '$id:$frames';
    if (id == null || frames <= 0 || key == _overviewKey) return;
    _overviewKey = key;
    _overviewPeaks = [];
    WidgetsBinding.instance.addPostFrameCallback((_) async {
      var failures = 0;
      while (mounted && _overviewKey == key) {
        try {
          final chunks = await _fetch(id, 0, frames, frames / 512, rate);
          if (!mounted || _overviewKey != key) return;
          setState(() => _overviewPeaks = chunks);
          if (!_unfinished(chunks)) return;
          failures = 0;
        } catch (_) {
          // An unavailable overview stays empty; the main waveform has its own
          // retry action and never substitutes synthetic samples.
          if (++failures >= _peaksTries) return;
        }
        await Future<void>.delayed(_peaksPause);
      }
    });
  }

  /// The frames that [_peaks] go over.
  (num, num)? get _peaksRange {
    final from = _peaks.firstOrNull?['start_frame'];
    final to = _peaks.lastOrNull?['end_frame'];
    return from is num && to is num && to > from ? (from, to) : null;
  }

  double get _waveformGain =>
      widget.enlargeWaveforms ? math.pow(10, 24 / 20).toDouble() : 1;

  void _retryWaveform() => setState(() {
    _requestKey = null;
    _peakError = null;
    if (_overviewPeaks.isEmpty) _overviewKey = null;
  });

  Widget? _headers;
  (ConsolePalette, double, int?, bool, bool, bool)? _headersOf;
  Map<int, PluginMark> _headerPlugins = const {};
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
    final canMenu = canMix || _offersPlugins;
    final of = (p, height, _selectedLane, canMix, canMenu, keys);
    final known = _headers;
    if (known != null &&
        _headersOf == of &&
        listEquals(_headerNames, names) &&
        setEquals(_headerMuted, muted) &&
        mapEquals(_headerPlugins, widget.plugins) &&
        setEquals(_headerSolo, solo)) {
      return known;
    }
    _headersOf = of;
    _headerNames = names;
    _headerMuted = muted;
    _headerSolo = solo;
    _headerPlugins = widget.plugins;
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
              onSolo: !canMix || !keys
                  ? null
                  : () {
                      final only = HardwareKeyboard.instance;
                      only.isControlPressed || only.isMetaPressed
                          ? _onlyTrack(i)
                          : _mixTrack(i, solo: true);
                    },
              plugins: widget.plugins[i] ?? PluginMark.none,
              onMenu: canMenu ? (lane, at) => _laneMenu(lane, i, at) : null,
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
    _maxZoom = math.max(1, frames / rate / _leastSeconds);
    if (recording || take != null) {
      // The tracks keep their scale and place when the timeline gets longer.
      if (_zoom > 1) {
        _zoom = (_zoom * frames / (_zoomFrames ?? frames)).clamp(1.0, _maxZoom);
      }
      _zoomFrames = frames;
    }
    final position =
        (s['transport'] == 'recording'
                ? s['recorded_frames']
                : s['position_frames'])
            as num?;
    final current =
        (_scrubTo ??
                (active
                    ? _seekTo ?? position?.toDouble() ?? 0.0
                    : widget.place?.toDouble() ?? 0.0))
            .clamp(0.0, frames);
    _head = recording || prepared && s['transport'] == 'playing'
        ? current / frames
        : null;
    final canLoop = widget.onLoopSelection != null;
    // Kept while the recorder is busy, or a key would lose its place.
    final canSeek =
        widget.onPlace != null ||
        prepared && caps['seek'] == true && !recording;
    _frames = frames;
    _rate = rate;
    _current = current;
    _canSeek = canSeek;
    _laneCount = laneCount;
    Offset inWindow(Offset at) =>
        at - Offset(_horizontal.offset, _vertical.offset);

    return LayoutBuilder(
      builder: (context, arrangementConstraints) {
        final labelWidth = RecorderArrangement.labelWidth(
          arrangementConstraints.maxWidth,
        );
        _takePlace(math.max(1, arrangementConstraints.maxWidth - labelWidth));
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
                                : 'Tracks not readable',
                            textAlign: TextAlign.center,
                            role: ConsoleTextRole.sectionTitle,
                          ),
                          if (!short && take != null) ...[
                            const SizedBox(height: 8),
                            Text(
                              'The tracks of this take could not be read.',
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
                      _laneHeight = laneHeight;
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
                      if (_head case final head?
                          when _follow &&
                              _marking.value == null &&
                              _grip == RecorderGrip.none) {
                        final x = head * width;
                        // Recording moves the view all the time, playback only
                        // when the position leaves it.
                        final target = recording
                            ? x - viewport * .8
                            : x < scrollOffset || x > scrollOffset + viewport
                            ? x - viewport * .1
                            : scrollOffset;
                        final to = target.clamp(0.0, width - viewport);
                        if ((scrollOffset - to).abs() > .5) {
                          WidgetsBinding.instance.addPostFrameCallback((_) {
                            if (!mounted ||
                                !_follow ||
                                !_horizontal.hasClients ||
                                _nextOffset != null) {
                              return;
                            }
                            _horizontal.jumpTo(
                              to.clamp(
                                0.0,
                                _horizontal.position.maxScrollExtent,
                              ),
                            );
                          });
                        }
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
                      final loop = switch (_marked) {
                        (final from, final to) => (from / frames, to / frames),
                        null => null,
                      };
                      _flags = _flagsIn(width / frames, scrollOffset, viewport);
                      final canMenu = widget.onMarkerMenu != null;
                      Widget inView(CustomPainter painter) => Positioned(
                        left: scrollOffset,
                        width: viewport,
                        top: 0,
                        bottom: 0,
                        child: RepaintBoundary(
                          child: CustomPaint(painter: painter),
                        ),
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
                                  child: _wheelSurface(
                                    _laneHeaders(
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
                                ),
                                Expanded(
                                  child: NotificationListener<ScrollStartNotification>(
                                    onNotification: (notification) {
                                      if (notification.dragDetails != null) {
                                        _free();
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
                                            // [RecorderMouse] has the mouse.
                                            supportedDevices: {
                                              ...PointerDeviceKind.values,
                                            }..remove(PointerDeviceKind.mouse),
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
                                                    final at = inWindow(
                                                      d.localPosition,
                                                    );
                                                    _goTo(
                                                      _flagAt(
                                                                at,
                                                                AppDesign
                                                                        .touchTarget /
                                                                    2,
                                                              )?.marker.frame
                                                              .toDouble() ??
                                                          _frameAt(at.dx),
                                                    );
                                                  }
                                                : null,
                                            onLongPressStart: (d) {
                                              if (_touchNavigation ||
                                                  !canLoop) {
                                                return;
                                              }
                                              final at =
                                                  (d.localPosition.dx / width)
                                                      .clamp(0.0, 1.0);
                                              _marking.value = (at, at);
                                            },
                                            onLongPressMoveUpdate: (d) {
                                              if (_touchNavigation) return;
                                              if (_marking.value case (
                                                final from,
                                                _,
                                              )) {
                                                _marking.value = (
                                                  from,
                                                  (d.localPosition.dx / width)
                                                      .clamp(0.0, 1.0),
                                                );
                                              }
                                            },
                                            onLongPressEnd: (d) {
                                              if (_touchNavigation) return;
                                              // Held without a drag.
                                              if (_marking.value == null &&
                                                      !canLoop ||
                                                  !_markRange(
                                                    width,
                                                    frames,
                                                    kTouchSlop,
                                                  )) {
                                                _tracksMenu(
                                                  inWindow(d.localPosition),
                                                  d.globalPosition,
                                                );
                                              }
                                            },
                                            child: _wheelSurface(
                                              overTimes: true,
                                              // Each in a layer of its own:
                                              // the waveforms cost most and
                                              // change least.
                                              // Only what is in view is
                                              // drawn: a long take is many
                                              // screens wide.
                                              Stack(
                                                clipBehavior: Clip.none,
                                                children: [
                                                  inView(
                                                    _LanesPainter(
                                                      palette: p,
                                                      laneHeight: laneHeight,
                                                      colors: colors,
                                                      start: -scrollOffset,
                                                      end:
                                                          (recording
                                                                  ? recordedFrames /
                                                                        frames
                                                                  : take == null
                                                                  ? 0
                                                                  : 1) *
                                                              width -
                                                          scrollOffset,
                                                      view: viewport,
                                                    ),
                                                  ),
                                                  inView(
                                                    _TimelinePainter(
                                                      palette: p,
                                                      laneHeight: laneHeight,
                                                      laneCount: laneCount,
                                                      seconds: frames / rate,
                                                      width: width,
                                                      offset: scrollOffset,
                                                      marking: _marking,
                                                      loop: loop,
                                                      loopOn: widget.loopOn,
                                                    ),
                                                  ),
                                                  if (_peaksRange case (
                                                    final from,
                                                    final to,
                                                  ))
                                                    Positioned(
                                                      left:
                                                          from / frames * width,
                                                      width:
                                                          (to - from) /
                                                          frames *
                                                          width,
                                                      top: 0,
                                                      bottom: 0,
                                                      child: RepaintBoundary(
                                                        child: CustomPaint(
                                                          painter: _WavesPainter(
                                                            palette: p,
                                                            waveformGain:
                                                                _waveformGain,
                                                            laneHeight:
                                                                laneHeight,
                                                            start: from,
                                                            end: to,
                                                            peaks: _peaks,
                                                            colors: colors,
                                                          ),
                                                        ),
                                                      ),
                                                    ),
                                                  if (_flags.isNotEmpty)
                                                    inView(
                                                      _FlagsPainter(
                                                        p,
                                                        _flags,
                                                        ruler: false,
                                                      ),
                                                    ),
                                                  inView(
                                                    _PositionPainter(
                                                      p,
                                                      current / frames * width -
                                                          scrollOffset,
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
                          Positioned(
                            left: labelWidth,
                            top: 0,
                            right: 0,
                            bottom: 0,
                            child: RecorderMouse(
                              gripAt: _gripAt,
                              onStart: _dragStart,
                              onDrag: _dragMove,
                              onEnd: _dragEnd,
                              onClick: _click,
                              onMenu: _tracksMenu,
                              onPan: (by) {
                                _free();
                                _scrollBy(_horizontal, -by.dx);
                                _scrollBy(_vertical, -by.dy);
                              },
                            ),
                          ),
                          if (_peakError != null)
                            Positioned(
                              top: rulerHeight + 8,
                              right: 8,
                              child: Semantics(
                                hint: _peakError!,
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
                              slider: canSeek,
                              label: canSeek ? 'Position' : null,
                              value: canSeek
                                  ? '${_clock(current / rate)} of ${_clock(frames / rate)}'
                                  : null,
                              increasedValue: canSeek
                                  ? _clock(
                                      math.min(frames, current + rate * 5) /
                                          rate,
                                    )
                                  : null,
                              decreasedValue: canSeek
                                  ? _clock(
                                      math.max(0, current - rate * 5) / rate,
                                    )
                                  : null,
                              onIncrease: canSeek ? () => _step(5) : null,
                              onDecrease: canSeek ? () => _step(-5) : null,
                              child: ConsoleFocus(
                                onTap: canSeek ? widget.onPlayPause : null,
                                onStep: !canSeek
                                    ? null
                                    : (on) {
                                        final by =
                                            HardwareKeyboard
                                                .instance
                                                .isShiftPressed
                                            ? 1.0
                                            : 5.0;
                                        _step(on ? by : -by);
                                      },
                                onEnd: !canSeek ? null : _seekEnd,
                                child: IgnorePointer(
                                  child: ClipRect(
                                    child: Stack(
                                      fit: StackFit.expand,
                                      children: [
                                        RepaintBoundary(
                                          child: CustomPaint(
                                            painter: _RulerPainter(
                                              times: _TimelinePainter(
                                                palette: p,
                                                seconds: frames / rate,
                                                width: width,
                                                offset: scrollOffset,
                                                marking: _marking,
                                                loop: loop,
                                                loopOn: widget.loopOn,
                                              ),
                                              flags: _FlagsPainter(
                                                p,
                                                _flags,
                                                ruler: true,
                                              ),
                                            ),
                                          ),
                                        ),
                                        RepaintBoundary(
                                          child: CustomPaint(
                                            painter: _PositionPainter(
                                              p,
                                              current / frames * width -
                                                  scrollOffset,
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
                          if (_flags.isNotEmpty)
                            Positioned(
                              left: labelWidth,
                              top: 0,
                              right: 0,
                              height: rulerHeight,
                              child: _flagButtons(seek: canSeek, menu: canMenu),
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
                      void move(double x, double overviewWidth) {
                        _free();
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
                            onMove: _free,
                            child: GestureDetector(
                              behavior: HitTestBehavior.opaque,
                              onTapDown: (d) => move(
                                d.localPosition.dx,
                                overviewBox.maxWidth,
                              ),
                              onSecondaryTapUp: (d) =>
                                  _overviewMenu(d.globalPosition),
                              onHorizontalDragUpdate: (d) => move(
                                d.localPosition.dx,
                                overviewBox.maxWidth,
                              ),
                              child: _wheelSurface(
                                Stack(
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
                                          [
                                            for (final marker
                                                in widget.store.markersOf(
                                                  widget.previewTakeId,
                                                ))
                                              marker.frame,
                                          ],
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

/// A marker that is drawn: where it is in the view, and the width of its name,
/// which is nothing without room for it.
typedef _Flag = ({RecorderMarker marker, String name, double x, double width});

/// The markers: their names on the ruler, and a thin line through the tracks.
class _FlagsPainter extends CustomPainter {
  const _FlagsPainter(this.palette, this.flags, {required this.ruler});
  final ConsolePalette palette;
  final List<_Flag> flags;
  final bool ruler;

  /// Below the times.
  static const _height = AppDesign.spaceLg + 2;

  static TextPainter text(String name, Color? color) => TextPainter(
    text: TextSpan(
      text: name,
      style: AppDesign.type(AppDesign.caption, color: color),
    ),
    textDirection: TextDirection.ltr,
    maxLines: 1,
    ellipsis: '…',
  );

  @override
  void paint(Canvas canvas, Size size) {
    if (!ruler) {
      final line = Paint()..color = palette.mutedText.withValues(alpha: .6);
      for (final flag in flags) {
        canvas.drawRect(
          Rect.fromLTRB(
            flag.x,
            _RecorderArrangementState.rulerHeight,
            flag.x + 1,
            size.height,
          ),
          line,
        );
      }
      return;
    }
    final top = size.height - _height;
    for (final flag in flags) {
      if (flag.width > 0) {
        final tag = RRect.fromRectAndCorners(
          Rect.fromLTWH(flag.x, top, flag.width, _height),
          topRight: const Radius.circular(AppDesign.spaceXs),
          bottomRight: const Radius.circular(AppDesign.spaceXs),
        );
        canvas.drawRRect(tag, Paint()..color = palette.panel);
        canvas.drawRRect(
          tag.deflate(.5),
          Paint()
            ..style = PaintingStyle.stroke
            ..color = palette.lineCtl,
        );
        final name = text(flag.name, palette.text)
          ..layout(maxWidth: math.max(0, flag.width - AppDesign.spaceXs * 2.5));
        name.paint(
          canvas,
          Offset(
            flag.x + AppDesign.spaceXs * 1.5,
            top + (_height - name.height) / 2,
          ),
        );
        name.dispose();
      }
      canvas.drawRect(
        Rect.fromLTWH(flag.x, top, 2, _height),
        Paint()..color = palette.text,
      );
    }
  }

  @override
  bool shouldRepaint(covariant _FlagsPainter old) =>
      old.palette != palette || !listEquals(old.flags, flags);
}

/// The times over the tracks. They stay when the tracks scroll up and down.
class _RulerPainter extends CustomPainter {
  _RulerPainter({required this.times, required this.flags})
    : super(repaint: times.marking);
  final _TimelinePainter times;
  final _FlagsPainter flags;

  @override
  void paint(Canvas canvas, Size size) {
    canvas.drawRect(Offset.zero & size, Paint()..color = times.palette.well);
    times.paint(canvas, size);
    flags.paint(canvas, size);
  }

  @override
  bool shouldRepaint(covariant _RulerPainter old) =>
      times.shouldRepaint(old.times) || flags.shouldRepaint(old.flags);
}

/// The lanes and the length of the take on them.
class _LanesPainter extends CustomPainter {
  /// An end that is not in [view] is kept just outside of it, so that a scroll
  /// in the middle of the take draws nothing again.
  _LanesPainter({
    required this.palette,
    required this.laneHeight,
    required this.colors,
    required double start,
    required double end,
    required double view,
  }) : start = math.max(start, -_beside),
       end = math.min(end, view + _beside);
  static const _beside = AppDesign.spaceLg;
  final ConsolePalette palette;
  final double laneHeight;
  final List<Color> colors;

  /// Of what is recorded.
  final double start, end;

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
      if (end - start > 4) {
        final rect = RRect.fromRectAndRadius(
          Rect.fromLTRB(start + 2, y + 3, end - 2, y + laneHeight - 3),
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
      old.start != start ||
      old.end != end ||
      !listEquals(old.colors, colors);
}

/// Where the take plays or records.
class _PositionPainter extends CustomPainter {
  const _PositionPainter(this.palette, this.x);
  final ConsolePalette palette;

  /// In the view.
  final double x;

  @override
  void paint(Canvas canvas, Size size) {
    if (x < -7 || x > size.width + 7) return;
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
      old.palette != palette || old.x != x;
}

/// The times and the loop.
class _TimelinePainter extends CustomPainter {
  const _TimelinePainter({
    required this.palette,
    required this.seconds,
    required this.width,
    required this.offset,
    required this.marking,
    required this.loop,
    required this.loopOn,
    this.laneHeight = 0,
    this.laneCount = 0,
  }) : super(repaint: marking);
  final ConsolePalette palette;
  final double laneHeight;

  /// None for the ruler, which has the times in words.
  final int laneCount;

  /// Of the whole timeline, and where the view of it starts.
  final double seconds, width, offset;

  /// As shares of the timeline.
  final (double, double)? loop;

  /// One that does not repeat is only a line on the ruler.
  final bool loopOn;

  /// The part being marked, shown in place of the other one.
  final ValueNotifier<(double, double)?> marking;

  @override
  void paint(Canvas canvas, Size size) {
    final ruler = laneCount == 0;
    if (marking.value ?? loop case (final from, final to)) {
      final on = loopOn || marking.value != null;
      final part = Rect.fromLTRB(
        (math.min(from, to) * width - offset).clamp(0.0, size.width),
        0,
        (math.max(from, to) * width - offset).clamp(0.0, size.width),
        size.height,
      );
      if (ruler) {
        canvas.drawRect(
          Rect.fromLTRB(part.left, size.height - 12, part.right, size.height),
          Paint()..color = on ? palette.accent : palette.lineCtl,
        );
      }
      if (on) canvas.drawRect(part, Paint()..color = palette.rangeFill);
    }
    final grid = Paint()
      ..color = palette.line
      ..strokeWidth = 1;
    if (!ruler) {
      for (var i = 0; i <= laneCount; i++) {
        final y = _RecorderArrangementState.rulerHeight + i * laneHeight;
        canvas.drawLine(Offset(0, y), Offset(size.width, y), grid);
      }
    }
    final desiredStep = seconds / width * 120;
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
    final digits = step < 1
        ? math.max(1, -(math.log(step) / math.ln10 + 1e-9).floor())
        : 0;
    final scale = math.pow(10, digits).toInt();
    final firstTick = (offset / width * seconds / step).floor();
    final lastTick = ((offset + size.width) / width * seconds / step).ceil();
    for (var i = firstTick; i <= lastTick; i++) {
      final x = i * step / seconds * width - offset;
      canvas.drawLine(Offset(x, 0), Offset(x, size.height), grid);
      if (!ruler) continue;
      // Rounded once, or 59.99 would become 0:60.
      final units = (i * step * scale).round();
      final fraction = digits == 0
          ? ''
          : '.${'${units % scale}'.padLeft(digits, '0')}';
      final whole = units ~/ scale;
      final text = TextPainter(
        text: TextSpan(
          text: '${whole ~/ 60}:${'${whole % 60}'.padLeft(2, '0')}$fraction',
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
      old.seconds != seconds ||
      old.width != width ||
      old.offset != offset ||
      old.loop != loop ||
      old.loopOn != loopOn;
}

/// One line from top to bottom for each step of [values], around [middle].
Float32List _waveLines(
  Float32List values, {
  required double left,
  required double step,
  required double middle,
  required double amp,
  required double gain,
  required double least,
}) {
  final lines = Float32List(values.length * 2);
  for (var i = 0; i + 1 < values.length; i += 2) {
    final x = left + step * (i / 2 + .5);
    final top = middle - (values[i + 1] * gain).clamp(-1, 1) * amp;
    final bottom = middle - (values[i] * gain).clamp(-1, 1) * amp;
    lines[i * 2] = x;
    lines[i * 2 + 1] = top;
    lines[i * 2 + 2] = x;
    lines[i * 2 + 3] = math.max(bottom, top + least);
  }
  return lines;
}

/// The waveforms, in a layer that a scroll does not paint again.
class _WavesPainter extends CustomPainter {
  const _WavesPainter({
    required this.palette,
    required this.laneHeight,
    required this.start,
    required this.end,
    required this.peaks,
    required this.colors,
    required this.waveformGain,
  });
  final ConsolePalette palette;
  final double laneHeight, waveformGain;

  /// The frames that the layer goes over.
  final num start, end;
  final List<Color> colors;
  final List<Map<String, dynamic>> peaks;

  @override
  void paint(Canvas canvas, Size size) {
    final wave = Paint()..color = palette.meter;
    final amp = laneHeight / 2 - AppDesign.spaceSm;
    final pixels = size.width / (end - start);
    for (final chunk in peaks) {
      final channels = chunk['channels'];
      final from = chunk['start_frame'];
      final to = chunk['end_frame'];
      if (channels is! List || from is! num || to is! num) {
        continue;
      }
      for (
        var channel = 0;
        channel < math.min(colors.length, channels.length);
        channel++
      ) {
        wave.color = colors[channel];
        final values = channels[channel];
        if (values is! Float32List || values.isEmpty) continue;
        final step = (to - from) / (values.length / 2) * pixels;
        // No gaps where the steps are wider than a pixel, as while recording.
        wave.strokeWidth = math.max(1, step + .5);
        canvas.drawRawPoints(
          PointMode.lines,
          _waveLines(
            values,
            left: (from - start) * pixels,
            step: step,
            middle:
                _RecorderArrangementState.rulerHeight +
                channel * laneHeight +
                laneHeight / 2,
            amp: amp,
            gain: waveformGain,
            // A silent or very quiet step still needs a visible center line.
            least: 1,
          ),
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
      old.start != start ||
      old.end != end;
}

class _OverviewPainter extends CustomPainter {
  _OverviewPainter(
    this.p,
    this.peaks,
    this.frames,
    this.laneCount,
    this.waveformGain,
    this.markers,
  );

  /// The frames of the markers.
  final List<int> markers;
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
      if (channels is! List || start is! num || end is! num) {
        continue;
      }
      for (
        var channel = 0;
        channel < math.min(laneCount, channels.length);
        channel++
      ) {
        final values = channels[channel];
        if (values is! Float32List || values.isEmpty) continue;
        c.drawRawPoints(
          PointMode.lines,
          _waveLines(
            values,
            left: start / frames * size.width,
            step: (end - start) / (values.length / 2) / frames * size.width,
            middle: size.height / 2,
            amp: amp,
            gain: waveformGain,
            least: 0,
          ),
          paint,
        );
      }
    }
    // Above the waves, which leave this room.
    final tick = Paint()..color = p.mutedText;
    for (final frame in markers) {
      c.drawRect(
        Rect.fromLTWH(
          (frame / frames * size.width).clamp(0.0, size.width - 1),
          0,
          1,
          AppDesign.spaceSm,
        ),
        tick,
      );
    }
  }

  @override
  bool shouldRepaint(covariant _OverviewPainter old) =>
      old.p != p ||
      old.peaks != peaks ||
      old.frames != frames ||
      old.laneCount != laneCount ||
      old.waveformGain != waveformGain ||
      !listEquals(old.markers, markers);
}

/// The part of the take in view, and the position.
class _OverviewViewPainter extends CustomPainter {
  const _OverviewViewPainter(this.p, this.offset, this.viewport, this.position);
  final ConsolePalette p;
  final double offset, viewport, position;

  @override
  void paint(Canvas c, Size size) {
    final width = math.max(viewport * size.width, AppDesign.spaceXs);
    final rect = Rect.fromLTWH(
      math.min(offset * size.width, size.width - width),
      0,
      width,
      size.height,
    );
    c.drawRect(rect, Paint()..color = p.rangeFill);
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

/// Track header: colour stripe, number and name, and the keys for mute and solo
/// where they have room.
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
    required this.onMenu,
    required this.plugins,
  });
  final PluginMark plugins;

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

  /// Opens the choices beside the name or at a place of the window. Null while
  /// there are none.
  final void Function(BuildContext lane, Offset? at)? onMenu;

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
    final menu = onMenu;
    final hold = menu == null ? null : () => menu(context, null);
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
      size: ConsoleKeySize.compact,
      width: AppDesign.touchTarget,
      bodyWidth: AppDesign.touchTarget - AppDesign.spaceSm,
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
        if (plugins == PluginMark.plugins) 'with plugins',
        if (plugins == PluginMark.trouble) 'plugins have a problem',
      ].join(', '),
      excludeSemantics: true,
      onTap: select,
      onLongPress: hold,
      child: ConsoleFocus(
        onTap: select,
        onHold: hold,
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTap: select,
          onLongPressStart: menu == null
              ? null
              : (d) => menu(context, d.globalPosition),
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
                if (plugins != PluginMark.none)
                  Icon(
                    Icons.extension_outlined,
                    size: AppDesign.removeIconSize,
                    color: plugins == PluginMark.trouble
                        ? p.amber
                        : p.mutedText,
                  ),
                if (onMute != null)
                  const SizedBox(
                    width: AppDesign.touchTarget * 2 + AppDesign.spaceXs,
                  ),
                if (onMute == null && muted) state('M', p.readable(p.mute)),
                if (onSolo == null && solo) state('S', p.soloMark),
                SizedBox(
                  width: onMute == null ? AppDesign.spaceSm : AppDesign.spaceXs,
                ),
              ],
            ),
          ),
        ),
      ),
    );
    // Also over the keys.
    Widget clicks(Widget child) => GestureDetector(
      excludeFromSemantics: true,
      onSecondaryTapUp: menu == null
          ? null
          : (d) => menu(context, d.globalPosition),
      child: child,
    );
    final mute = onMute, solos = onSolo;
    if (mute == null || solos == null) return clicks(header);
    return clicks(
      Stack(
        alignment: Alignment.centerRight,
        children: [
          header,
          Padding(
            padding: const EdgeInsets.only(right: AppDesign.spaceXs),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                key('M', 'Mute', ConsoleKeyTone.mute, muted, mute),
                key('S', 'Solo', ConsoleKeyTone.solo, solo, solos),
              ],
            ),
          ),
        ],
      ),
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
  Widget build(BuildContext context) => ConsoleSectionBody(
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
  );
}

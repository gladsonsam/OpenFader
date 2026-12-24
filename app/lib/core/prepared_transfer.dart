import 'dart:async';

import 'package:flutter/foundation.dart';

import 'plain_error.dart';
import 'prepared_show.dart';
import 'scenes_store.dart' show ProtectedStrip;

enum PreparedPage {
  /// What can be put on the mixer, or copied from it.
  shows,

  /// What differs, to choose from it.
  review,

  /// What an undo brings back.
  back,

  /// How far a send is, and then what became of it.
  result,
}

String preparedChanges(int count) => count == 1 ? '1 change' : '$count changes';

String preparedSettings(int count) =>
    count == 1 ? '1 setting' : '$count settings';

/// The way of a prepared show to the connected mixer and back. It goes on
/// while its panel is closed, so that the mixer can be used meanwhile.
class PreparedTransfer extends ChangeNotifier {
  final PreparedShowStore store;

  /// What the open show of scenes protects is not chosen from the start.
  final List<ProtectedStrip> Function() protectable;
  final String Function() mixerName;

  /// The computer that keeps the prepared shows. Null for this device.
  final String? Function() savedOn;

  PreparedTransfer(
    this.store, {
    required this.protectable,
    required this.mixerName,
    required this.savedOn,
  }) {
    store.addListener(_followMixer);
  }

  late Object _session = store.preparedSession;
  Future<void> _work = Future.value();
  bool _disposed = false;

  PreparedPage _page = PreparedPage.shows;
  PreparedPage get page => _page;

  /// Null until they are read.
  List<PreparedModel>? _shows;
  List<PreparedModel>? get shows => _shows;

  /// How many are prepared for other mixers.
  int _others = 0;
  int get others => _others;

  bool _whole = false;
  bool get whole => _whole;
  set whole(bool value) {
    _whole = value;
    _changed();
  }

  PreparedReview? _review;
  PreparedReview? get review => _review;

  final _parts = <PreparedPart>{};

  /// Parts that somebody took out.
  final _refused = <PreparedPart>{};
  final _places = <String>{};
  final _slots = <int>{};

  /// What is protected and would change. Nothing of it is sent before
  /// somebody opens it here.
  List<ProtectedStrip> _protected = const [];
  List<ProtectedStrip> get protected => _protected;
  final _opened = <String>{};

  /// Something is protected on this mixer, whether it would change or not.
  bool _protects = false;
  bool get protects => _protects;

  bool _busy = false;
  bool get busy => _busy;

  /// Settings are on their way to the mixer.
  bool _writing = false;
  bool get writing => _writing;

  /// The work was asked to stop, and has not ended yet.
  bool _stopping = false;
  bool get stopping => _stopping;

  int _done = 0, _total = 0;
  double get share => _total == 0 ? 0 : _done / _total;

  PreparedOutcome? _outcome;
  PreparedOutcome? get outcome => _outcome;

  /// The connection that [outcome] belongs to.
  Object? _sentOver;

  String? _note;
  String? get note => _note;
  bool _problem = false;
  bool get problem => _problem;

  /// The panel is open.
  bool _open = false;

  /// A send ended while the panel was closed.
  bool _unseen = false;

  /// The bar tells about it, as the panel does not.
  bool get inBar => !_open && (_writing || _unseen);

  /// What the bar tells.
  String get summary => _writing
      ? 'Prepared show: $progress'
      : 'Prepared show: ${_note ?? result}';

  bool get summaryWarns =>
      !_writing &&
      (_problem || (_outcome?.arrived ?? 0) < (_outcome?.total ?? 0));

  String get progress =>
      _stopping ? 'Stopping, $_done of $_total' : '$_done of $_total';

  /// How [outcome] ended.
  String get result {
    final end = _outcome;
    if (end == null) return '';
    final where = end.undone ? 'back' : 'on the mixer';
    if (end.arrived == end.total) {
      return end.total == 1
          ? '1 setting is $where'
          : 'All ${end.total} settings are $where';
    }
    final some = '${end.arrived} of ${end.total} are $where';
    return switch (end.message) {
      final message? => '$message. $some',
      null => some,
    };
  }

  bool get canUndo =>
      _outcome?.canUndo == true && store.preparedUndo == _outcome!.review;

  /// How long [outcome] can be undone, or why it cannot.
  String get undoLimit => canUndo
      ? 'Undo works until a scene is recalled or the mixer disconnects.'
      : _sentOver != store.preparedSession
      ? 'Undo ended with the connection.'
      : _outcome?.canUndo == true
      ? 'This can no longer be undone.'
      : 'Nothing is left to undo.';

  void _changed() {
    if (!_disposed) notifyListeners();
  }

  void _say(String? note, {bool problem = false}) {
    _note = note;
    _problem = problem;
  }

  /// What was compared belongs to one connection. What was sent stays to be
  /// read.
  void _followMixer() {
    final session = store.preparedSession;
    if (session != _session) {
      _session = session;
      _shows = null;
      if (!_writing &&
          const {PreparedPage.review, PreparedPage.back}.contains(_page)) {
        _leave();
        _say('The mixer changed. Open the show again.', problem: true);
      }
      if (_open && !_busy && _page == PreparedPage.shows) {
        unawaited(load(keepNote: true));
      }
    }
    if (_open) _changed();
  }

  void _leave() {
    _page = PreparedPage.shows;
    _review = null;
    _outcome = null;
  }

  Future<void> _run(
    Future<void> Function() work, {
    bool writing = false,
    bool keepNote = false,
  }) {
    if (_busy || _disposed) return Future.value();
    _busy = true;
    _writing = writing;
    _stopping = false;
    if (!keepNote) _say(null);
    _changed();
    return _work = _finish(work);
  }

  Future<void> _finish(Future<void> Function() work) async {
    final session = _session;
    try {
      await work();
    } catch (error) {
      _say(plainError(error), problem: true);
    }
    if (_writing) _unseen = !_open;
    _busy = _writing = _stopping = false;
    _changed();
    // The mixer changed meanwhile, and the list went with it.
    if (_open &&
        _shows == null &&
        _page == PreparedPage.shows &&
        session != _session) {
      unawaited(load(keepNote: true));
    }
  }

  /// The panel opens. With [undo] it shows what an undo brings back.
  Future<void> open({bool undo = false}) async {
    _open = true;
    final ended = _unseen;
    _unseen = false;
    if (_writing || ended && !undo) return _changed();
    // It was stopped when the panel closed.
    while (_busy) {
      await _work;
    }
    if (!_open || _disposed) return;
    _leave();
    if (undo) return _lookBack();
    await load();
  }

  /// The panel closed. What is only read ends with it, a send goes on.
  void close() {
    _open = false;
    if (_busy && !_writing) stop();
    _changed();
  }

  /// Somebody read in the bar what became of it.
  void dismiss() {
    _unseen = false;
    _changed();
  }

  void stop() {
    if (!_busy || _stopping) return;
    _stopping = true;
    store.stopPrepared();
    _changed();
  }

  Future<void> back() async {
    if (_busy) return;
    _leave();
    _say(null);
    _changed();
    if (_shows == null) await load();
  }

  void _keep(List<PreparedModel> all) {
    final kept = [
      for (final show in all)
        if (show.edits > 0 || show.taken || show.problem != null) show,
    ];
    final shows = [
      for (final show in kept)
        if (show.driver == store.preparedDriver) show,
    ];
    _shows = shows;
    _others = kept.length - shows.length;
  }

  Future<void> load({bool keepNote = false}) =>
      _run(keepNote: keepNote, () async => _keep(await store.preparedModels()));

  Future<void> discard(PreparedModel show) =>
      _run(() async => _keep(await store.discardPrepared(show)));

  /// Copies the mixer. Null where that failed, and not taken where an earlier
  /// prepared show would be lost.
  Future<PreparedTaken?> copy({bool replace = false}) async {
    PreparedTaken? copied;
    await _run(() async {
      final taken = await store.takeShow(replace: replace);
      copied = taken;
      if (!taken.taken) return;
      _keep(await store.preparedModels());
      final saved = switch (savedOn()) {
        final computer? => 'Saved on $computer.',
        null => 'Saved. Open it with Prepare a show.',
      };
      _say(
        taken.missing == 0
            ? saved
            : '$saved The mixer did not send '
                  '${preparedSettings(taken.missing)}.',
        problem: taken.missing > 0,
      );
    });
    return copied;
  }

  Future<void> compare(PreparedModel show) => _run(() async {
    final session = store.preparedSession;
    final strips = protectable().where((strip) => strip.chosen).toList();
    final review = await store.comparePrepared(
      show,
      // Without changes there is only what was copied.
      whole: _whole || show.edits == 0,
      protected: [for (final strip in strips) ...strip.keys],
    );
    if (session != store.preparedSession) {
      throw StateError('The mixer changed. Open the show again.');
    }
    _review = review;
    _page = PreparedPage.review;
    final reached = {
      for (final row in review.rows) ...row.reaches,
      for (final effect in review.effects) ...effect.reaches,
    };
    _protects = strips.isNotEmpty;
    _protected = [
      for (final strip in strips)
        if (strip.keys.any(reached.contains)) strip,
    ];
    _opened.clear();
    _refused.clear();
    _slots
      ..clear()
      ..addAll(review.effects.map((effect) => effect.slot));
    _parts
      ..clear()
      ..addAll(review.parts.where((part) => part.usual));
    _places
      ..clear()
      ..addAll(review.places.map((place) => place.id));
  });

  Future<void> _lookBack() => _run(() async {
    _page = PreparedPage.back;
    try {
      _review = await store.preparedBack();
    } catch (_) {
      _leave();
      await _refresh();
      rethrow;
    }
  });

  /// The keys of what is protected and was not opened.
  Set<String> get closed => {
    for (final strip in _protected)
      if (!isOpened(strip)) ...strip.keys,
  };

  PreparedChoice choice(PreparedReview review) => review.choose(
    parts: _parts,
    refused: _refused,
    places: _places,
    slots: _slots,
    closed: closed,
  );

  bool isOpened(ProtectedStrip strip) => strip.keys.every(_opened.contains);
  bool hasPart(PreparedPart part) => _parts.contains(part);
  bool hasPlace(String id) => _places.contains(id);
  bool hasSlot(int slot) =>
      _parts.contains(PreparedPart.effects) && _slots.contains(slot);

  void flipProtected(ProtectedStrip strip) {
    isOpened(strip)
        ? _opened.removeAll(strip.keys)
        : _opened.addAll(strip.keys);
    _changed();
  }

  void _setPart(PreparedPart part, bool on) {
    (on ? _parts : _refused).add(part);
    (on ? _refused : _parts).remove(part);
  }

  void flipPart(PreparedPart part) {
    final on = !_parts.contains(part);
    _setPart(part, on);
    if (on && part == PreparedPart.effects) {
      _slots.addAll([...?_review?.effects.map((effect) => effect.slot)]);
    }
    _changed();
  }

  void flipSlot(int slot) {
    if (hasSlot(slot)) {
      _slots.remove(slot);
      if (_slots.isEmpty) _setPart(PreparedPart.effects, false);
    } else {
      // Only the one that was tapped.
      if (!_parts.contains(PreparedPart.effects)) _slots.clear();
      _setPart(PreparedPart.effects, true);
      _slots.add(slot);
    }
    _changed();
  }

  void flipPlace(String id) {
    if (!_places.remove(id)) _places.add(id);
    _changed();
  }

  void setPlaces(Iterable<String> ids, bool on) {
    on ? _places.addAll(ids) : _places.removeAll(ids.toList());
    _changed();
  }

  Future<void> put() async {
    final review = _review;
    if (review == null || _page != PreparedPage.review) return;
    final chosen = choice(review);
    await _send(
      PreparedPage.review,
      chosen.count,
      () => store.putPrepared(review, chosen, _tell),
    );
  }

  /// Takes back what [page] shows, or what [outcome] says is on the mixer.
  Future<void> undo() async {
    final from = _page;
    final id = _outcome?.review ?? _review?.id;
    if (id == null || from == PreparedPage.review) return;
    final count = _outcome?.arrived ?? _review?.count ?? 0;
    await _send(from, count, () => store.undoPrepared(id, _tell));
  }

  void _tell(int done, int total) {
    if (!_writing) return;
    _done = done;
    _total = total;
    _changed();
  }

  Future<void> _send(
    PreparedPage from,
    int count,
    Future<PreparedOutcome> Function() work,
  ) async {
    if (_busy) return;
    final outcome = _outcome;
    final sentOver = _sentOver;
    final session = store.preparedSession;
    _done = 0;
    _total = count;
    _outcome = null;
    _sentOver = session;
    _page = PreparedPage.result;
    await _run(writing: true, () async {
      try {
        _outcome = await work();
        _review = null;
      } catch (_) {
        // Nothing was sent, or nobody knows. What was compared is only true
        // on the same connection.
        if (from == PreparedPage.result || session == store.preparedSession) {
          _page = from;
          _outcome = outcome;
          _sentOver = sentOver;
        } else {
          _leave();
        }
        await _refresh();
        rethrow;
      }
    });
  }

  /// The list also says whether the last send can still be undone.
  Future<void> _refresh() async {
    try {
      _keep(await store.preparedModels());
    } catch (_) {
      // It is read again where it is shown.
      _shows = null;
    }
  }

  @override
  void dispose() {
    _disposed = true;
    store.removeListener(_followMixer);
    super.dispose();
  }
}

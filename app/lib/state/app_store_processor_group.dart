part of 'app_store.dart';

/// One request lane, one identity and one expiring permit shared with the
/// group editor. Nothing from the local library supplies a processor value.
class _GroupProcessors implements ProcessorGroupStore {
  final _AppStoreLocalGroups host;
  _GroupProcessors(this.host);
  ProcessorGroupOptions? options;
  ProcessorGroupCapture? review;

  @override
  String? unavailable(LocalGroupMenu menu, List<String> keys) {
    if (host.engine.clientPolicy?.allowsChannels == false) {
      return ProcessorGroupStore.none;
    }
    if (!host.localGroupsCurrent(menu)) return 'Reopen groups';
    if (keys.length < 2) return 'Select two inputs';
    if (keys.length > menu.maxMembers || keys.toSet().length != keys.length) {
      return 'Check the selection';
    }
    if (keys.any((key) => menu.pair(key) != null)) return 'Use unlinked inputs';
    if (keys.any((key) => !host.localMemberAvailable(menu, key))) {
      return 'Inputs unavailable';
    }
    if (!host.engine.channelProcessingGuard ||
        !host.engine.inputProcessorGuard ||
        !DynKind.values.any((kind) => _grid(menu, keys, kind) != null)) {
      return ProcessorGroupStore.none;
    }
    return null;
  }

  ParameterGrid? _grid(LocalGroupMenu menu, List<String> keys, DynKind kind) {
    final field = kind.thresholdField, engine = host.engine;
    final meta = engine.parameterMetadata[field];
    if (meta == null || meta['kind'] != 'float' || meta['unit'] != 'dB') {
      return null;
    }
    final grid = ParameterGrid.forGroup(
      parameterPresentation(meta, (_) => null),
    );
    if (grid == null || grid.logarithmic) return null;
    for (final key in keys) {
      final strip = engine.strips.where((s) => s.key == key).singleOrNull;
      if (strip == null ||
          engine.givenName(strip) != menu.names[key] ||
          !host._stripParamApplies(strip.ch, field) ||
          !host._accessParamAllowed(strip.ch, field) ||
          host._inputScope(strip.ch, field)?.members.singleOrNull != strip.ch ||
          host._presetEditingBlocked(strip.ch, field) ||
          ps.isPending(host._maps, strip.ch, field)) {
        return null;
      }
    }
    return grid;
  }

  bool _valid(ProcessorGroupOptions shown, DynKind kind) {
    if (!identical(options, shown) ||
        unavailable(shown.menu, shown.keys) != null) {
      return false;
    }
    final original = shown.fields[kind],
        now = _grid(shown.menu, shown.keys, kind);
    return original != null &&
        now != null &&
        original.min == now.min &&
        original.max == now.max &&
        original.intervals == now.intervals &&
        original.free == now.free;
  }

  bool get scopeCurrent {
    final shown = review;
    return shown != null && _valid(shown.options, shown.kind);
  }

  @override
  bool current(ProcessorGroupCapture shown) {
    if (!identical(review, shown) ||
        !scopeCurrent ||
        host._localToken == null ||
        host._localClock.elapsedMilliseconds >= host._localUntil) {
      return false;
    }
    final field = shown.kind.thresholdField,
        grid = shown.options.fields[shown.kind]!;
    for (var i = 0; i < shown.before.length; i++) {
      final key = shown.options.keys[i];
      final strip = host.engine.strips.where((s) => s.key == key).single;
      // Only the complete provider receipt can confirm a move. A newer
      // conflicting local observation can invalidate the review.
      if (!host.engine.valueKnown(strip.ch, field)) continue;
      final value = host.engine.params[strip.ch]?[field];
      if (value is! num ||
          !grid.includes(value.toDouble()) ||
          !grid.same(value.toDouble(), shown.before[i])) {
        return false;
      }
    }
    return true;
  }

  bool allowed(_LocalRequest req, Map command) {
    if (req.operation == 'inspect') return true;
    final menu = options;
    if (menu == null) return false;
    if (req.capturing) {
      final kind = menu.fields.keys
          .where((k) => k.thresholdField == command['field'])
          .singleOrNull;
      final keys = command['strips'];
      return kind != null &&
          _valid(menu, kind) &&
          keys is List &&
          listEquals<Object?>(keys, menu.keys);
    }
    final shown = review;
    return req.operation == 'apply' &&
        req.token == host._localToken &&
        shown != null &&
        current(shown) &&
        shown.deltas.contains(command['delta_db']);
  }

  void _ready() {
    if (host._localSaving ||
        host._localRequest != null ||
        host._localReceipt != null) {
      throw const LocalGroupException('Finish the current group');
    }
    host._clearLocal(release: true, expired: true);
  }

  @override
  Future<ProcessorGroupOptions> inspect(
    LocalGroupMenu menu,
    List<String> selected,
  ) async {
    final keys = List<String>.unmodifiable(selected);
    final reason = unavailable(menu, keys);
    if (reason != null) throw LocalGroupException(reason);
    _ready();
    options = null;
    final req = host._requestLocal(
      menu.owner as _LocalOwner,
      'inspect',
      processor: true,
    );
    final result = await req.done.future;
    final inputs = result['strips'], fields = result['fields'];
    const blocked = LocalGroupException(ProcessorGroupStore.none);
    if (result['status'] != 'available' ||
        inputs is! List ||
        fields is! List ||
        inputs.any((key) => key is! String) ||
        inputs.toSet().length != inputs.length ||
        !keys.every(inputs.contains) ||
        unavailable(menu, keys) != null) {
      throw blocked;
    }
    final offered = <DynKind, ParameterGrid>{};
    for (final kind in DynKind.values) {
      final grid = _grid(menu, keys, kind);
      final row = fields
          .whereType<Map>()
          .where((v) => v['id'] == kind.thresholdField)
          .singleOrNull;
      if (grid == null ||
          row == null ||
          row['min_db'] != grid.min ||
          row['max_db'] != grid.max ||
          (row['free'] == true) != grid.free ||
          row['step_db'] != (grid.max - grid.min) / grid.intervals) {
        continue;
      }
      offered[kind] = grid;
    }
    if (offered.isEmpty) throw blocked;
    return options = ProcessorGroupOptions(menu, keys, offered);
  }

  @override
  Future<ProcessorGroupCapture> capture(
    ProcessorGroupOptions menu,
    DynKind kind,
  ) async {
    if (!_valid(menu, kind)) {
      throw const LocalGroupException('Check the inputs');
    }
    _ready();
    final req = host._requestLocal(
      menu.menu.owner as _LocalOwner,
      'capture',
      processor: true,
      field: kind.thresholdField,
      keys: menu.keys,
    );
    final result = await req.done.future;
    if (result['status'] != 'captured') {
      throw LocalGroupException.fromResult(result, writing: false);
    }
    try {
      final expiry = Completer<void>();
      final capture = ProcessorGroupCapture.parse(
        menu,
        kind,
        result,
        expiry.future,
      );
      if (!_valid(menu, kind)) {
        throw const LocalGroupException('Inputs changed');
      }
      host._retainLocal(req, result, expiry);
      review = capture;
      if (!current(capture)) {
        host._clearLocal();
        throw const LocalGroupException('Inputs changed. Read again');
      }
      return capture;
    } on LocalGroupException {
      host._releaseResult(req, result);
      rethrow;
    }
  }

  @override
  Future<ProcessorGroupReceipt> apply(
    ProcessorGroupCapture shown,
    double delta,
  ) async {
    if (!current(shown) || !shown.deltas.contains(delta)) {
      throw const LocalGroupException('Review expired');
    }
    final req = host._requestLocal(
      shown.options.menu.owner as _LocalOwner,
      'apply',
      processor: true,
      token: host._localToken,
      delta: delta,
    );
    final result = await req.done.future.whenComplete(() => host._clearLocal());
    return ProcessorGroupReceipt.parse(shown, delta, result);
  }

  @override
  void close(LocalGroupMenu menu) {
    if (!identical(menu, host._localMenu)) return;
    final req = host._localRequest;
    if (req != null && req.processor) {
      if (req.writing) {
        host._stopLocal(req);
      } else {
        host._failLocal(req);
      }
    }
    if (review != null) host._clearLocal(release: req == null, expired: true);
    options = null;
  }
}

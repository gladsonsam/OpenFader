part of 'native_library.dart';

/// Building the toolbar only checks the registered policy and session.
/// Inspect and refresh are deferred until the operator opens the picker.
VoidCallback? snapshotStepShortcut(
  BuildContext context,
  ScenesStore store,
  VoidCallback disarm,
) {
  final endpoint = store.nativeEndpoint;
  if (endpoint == null ||
      endpoint.address.isEmpty && endpoint.name.isEmpty ||
      !store.nativeWritable ||
      !nativeLibraryPolicy(endpoint.driver).supportsSnapshotSteps) {
    return null;
  }
  return () {
    if (!context.mounted ||
        ModalRoute.of(context)?.isCurrent == false ||
        store.nativeEndpoint != endpoint ||
        !store.nativeWritable) {
      return;
    }
    showDialog<void>(
      context: context,
      barrierDismissible: false,
      builder: (_) => _SnapshotSteps(store, endpoint, disarm),
    );
  };
}

class _SnapshotSteps extends StatefulWidget {
  final ScenesStore store;
  final NativeEndpoint endpoint;
  final VoidCallback disarm;
  const _SnapshotSteps(this.store, this.endpoint, this.disarm);
  @override
  State<_SnapshotSteps> createState() => _SnapshotStepsState();
}

class _SnapshotStepsState extends State<_SnapshotSteps>
    with WidgetsBindingObserver, _SlotActions {
  @override
  ScenesStore get store => widget.store;
  NativeLibraryVm? _view;
  Object? _captured;
  List<Map<String, dynamic>> _named = const [];
  int _position = 0;
  int _revision = 0;
  bool _reading = false;
  bool _reviewing = false;
  Object? _request;
  String? _notice, _detail;

  // A confirmation may be open while another local task is busy. Only
  // disarm a native request we actually started from this picker.
  @override
  Future<NativeActionResult> _slotCommand(
    Map<String, dynamic> action,
    Object captured,
  ) async {
    // Browsing leaves controller pickup intact. Only confirmed recall
    // changes its reference levels and requires disarming it.
    if (action['op'] == 'recall') {
      widget.disarm();
      if (!_slotContextActive || captured != store.nativeContext) {
        return NativeActionResult.rejected;
      }
    }
    final request = _request = Object();
    try {
      return await super._slotCommand(action, captured);
    } finally {
      if (identical(_request, request)) _request = null;
    }
  }

  bool get _sameEndpoint =>
      mounted &&
      store.nativeEndpoint == widget.endpoint &&
      store.nativeWritable;
  bool get _ready =>
      _sameEndpoint &&
      !store.busy &&
      WidgetsBinding.instance.lifecycleState == AppLifecycleState.resumed;

  @override
  bool get _slotContextActive =>
      _ready &&
      _view != null &&
      store.nativeLibrary == _view &&
      store.nativeContext == _captured;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _refresh();
    });
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state != AppLifecycleState.resumed &&
        (_reading || _reviewing || _view != null)) {
      final pending = _request != null && store.nativeBusy && _sameEndpoint;
      _revision++;
      if (pending) store.cancelNativeAction();
      _finish(
        _reviewing && pending ? 'Recall unconfirmed' : 'Read again',
        pending ? store.nativeStatus : null,
      );
    } else if (state == AppLifecycleState.resumed) {
      setState(() {});
    }
  }

  void _finish(String notice, String? detail) {
    setState(() {
      _reading = false;
      _reviewing = false;
      _view = null;
      _captured = null;
      _named = const [];
      _notice = notice;
      _detail = detail;
    });
  }

  Future<void> _refresh() async {
    if (!_ready || _reading || _reviewing) return;
    final run = ++_revision;
    setState(() {
      _reading = true;
      _view = null;
      _named = const [];
      _notice = null;
      _detail = null;
    });
    bool active() => mounted && run == _revision;
    Future<NativeLibraryVm?> read(String op) async {
      final result = await _slotCommand({'op': op}, store.nativeContext);
      if (!active() ||
          !_ready ||
          result != NativeActionResult.confirmed ||
          !store.nativeLastConfirmed) {
        return null;
      }
      return store.nativeLibrary;
    }

    final first = await read('inspect');
    if (!active()) return;
    // Some providers use refresh to transfer show files. Never run such a
    // refresh here, and never rely on a cached list to arm a recall.
    if (first == null ||
        store.nativeLibrary != first ||
        !_ready ||
        !first.connected ||
        !first.readOnlyRefresh ||
        first.authority != 'mixer' ||
        first.guard['provider'] != widget.endpoint.driver) {
      _finish('Snapshots unavailable', store.nativeStatus);
      return;
    }
    final next = await read('refresh');
    if (!active()) return;
    if (next == null ||
        store.nativeLibrary != next ||
        !_ready ||
        next.guard['generation'] != first.guard['generation'] ||
        next.guard['provider'] != first.guard['provider'] ||
        (next.guard['revision'] as int) <= (first.guard['revision'] as int) ||
        !nativeLibraryPolicy(next.guard['provider'])
            .acceptsStepInventory(next)) {
      _finish('Read again', store.nativeStatus);
      return;
    }
    // The last *saved or loaded* position is an anchor, not proof of the
    // current audio. Ordinary blank names are never treated as free slots.
    final named = next.slots
        .where((row) => (row['name'] as String).trim().isNotEmpty)
        .map((row) => Map<String, dynamic>.unmodifiable(row))
        .toList(growable: false);
    if (named.isEmpty) {
      _finish('No named snapshots', next.limitations);
      return;
    }
    setState(() {
      _reading = false;
      _view = next;
      _captured = store.nativeContext;
      _named = named;
      _position = next.guard['last_slot'] as int;
    });
  }

  Future<void> _recall(Map<String, dynamic> row) async {
    if (_reviewing ||
        ModalRoute.of(context)?.isCurrent == false ||
        !_slotContextActive ||
        !_named.contains(row) ||
        row['slot'] != _position) {
      return;
    }
    final run = _revision;
    final view = _view!;
    setState(() => _reviewing = true);
    final reply = await _editSlot(
      context,
      view,
      row,
      'recall',
      _captured!,
      nativeLibraryPolicy(view.guard['provider']),
    );
    if (!mounted || run != _revision) return;
    if (reply == null && _slotContextActive) {
      setState(() => _reviewing = false);
      return;
    }
    // A transport receipt cannot establish the resulting mix. Never
    // advance, refresh, retry, or offer another write automatically.
    final message = switch (reply?.result) {
      null => 'Read again',
      NativeActionResult.rejected => 'Recall refused',
      NativeActionResult.confirmed => 'Recall sent',
      _ => 'Recall unconfirmed',
    };
    _finish(message, reply == null ? null : store.nativeStatus);
  }

  Widget _picker(NativeLibraryVm view) {
    final previous = _named
        .where((row) => (row['slot'] as int) < _position)
        .lastOrNull;
    final next = _named
        .where((row) => (row['slot'] as int) > _position)
        .firstOrNull;
    final row = _selected;
    final mask = row?['scope'] as String?;
    final enabled = mask?.split('').where((flag) => flag == '+').length;
    Widget arrow(String label, IconData icon, Map<String, dynamic>? target) =>
        IconButton(
          tooltip: label,
          icon: Icon(icon),
          onPressed: target == null || _reviewing
              ? null
              : () => setState(() => _position = target['slot'] as int),
        );
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        if (row != null && _position == view.guard['last_slot'])
          Text(
            'Last reported',
            style: AppDesign.type(
              13,
              color: ConsolePalette.of(context).mutedText,
            ),
          ),
        Row(
          children: [
            arrow('Previous named snapshot', Icons.chevron_left, previous),
            Expanded(
              child: Semantics(
                liveRegion: true,
                child: Text(
                  row == null ? 'Choose a slot' : '$_position · ${row["name"]}',
                  textAlign: TextAlign.center,
                  style: AppDesign.type(18, weight: FontWeight.w600),
                ),
              ),
            ),
            arrow('Next named snapshot', Icons.chevron_right, next),
          ],
        ),
        if (row != null)
          TextButton.icon(
            icon: const Icon(Icons.tune, size: 18),
            onPressed: _reviewing
                ? null
                : () => _scope(context, view, row, readOnly: true),
            label: Text('Scope · $enabled/${mask!.length}'),
          ),
      ],
    );
  }

  Map<String, dynamic>? get _selected =>
      _named.where((row) => row['slot'] == _position).firstOrNull;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: store,
    builder: (context, _) {
      final available = _slotContextActive;
      final waiting = _reading || _reviewing && store.nativeBusy;
      final message =
          _notice ?? (_sameEndpoint ? 'Read again' : 'Mixer or access changed');
      final row = available ? _selected : null;
      return PopScope(
        canPop: !_reviewing && !_reading,
        child: AlertDialog(
          backgroundColor: ConsolePalette.of(context).panel,
          scrollable: true,
          insetPadding: const EdgeInsets.all(16),
          constraints: const BoxConstraints(maxWidth: 380),
          title: Row(
            children: [
              const Expanded(child: Text('Snapshots')),
              IconButton(
                tooltip: 'Refresh snapshots',
                onPressed: _ready && !_reading && !_reviewing ? _refresh : null,
                icon: const Icon(Icons.refresh),
              ),
            ],
          ),
          content: SizedBox(
            width: 304,
            child: waiting
                ? LinearProgressIndicator(
                    semanticsLabel: _reading
                        ? 'Reading snapshots'
                        : 'Sending recall',
                  )
                : available
                ? _picker(_view!)
                : Column(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      Semantics(liveRegion: true, child: Text(message)),
                      if (_detail != null && _sameEndpoint)
                        ExpansionTile(
                          title: const Text('Details'),
                          children: [Text(_detail!)],
                        ),
                    ],
                  ),
          ),
          actions: [
            TextButton(
              onPressed: _reviewing
                  ? null
                  : () {
                      _revision++;
                      if (_request != null &&
                          store.nativeBusy &&
                          _sameEndpoint) {
                        store.cancelNativeAction();
                      }
                      Navigator.pop(context);
                    },
              child: const Text('Close'),
            ),
            if (row != null)
              FilledButton(
                onPressed: _reviewing ? null : () => _recall(row),
                child: const Text('Recall…'),
              ),
          ],
          shape: const RoundedRectangleBorder(borderRadius: AppDesign.radius),
          actionsOverflowButtonSpacing: AppDesign.spaceSm,
          buttonPadding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceXs),
        ),
      );
    },
  );
}

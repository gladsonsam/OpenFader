// Snapshot library plus named show capture and recall.
// Local transactions and guarded provider operations keep separate authorities.
// Screens stay constructor-injected so Area A can implement the store.
import 'dart:math' as math;
import 'package:material_ui/material_ui.dart';

import '../engine.dart' show NativeSnapshotsVm, NativeSnapshotsStatus;
import '../core/scenes_store.dart';
import '../mixer/components/layer_action_review.dart';
import '../widgets/native_library.dart';
import '../ui/console.dart';

String _slotNumber(int number) => number.toString().padLeft(3, '0');

/// Digits of one width, so that the names after them start at one place.
TextStyle _numberStyle(Color color) => AppDesign.text(
    color: color, features: const [FontFeature.tabularFigures()]);

class U4ScenesPage extends StatefulWidget {
  final ScenesStore store;
  final VoidCallback? onOpenSceneFile;

  /// Null where the mixer takes no show that was made without it.
  final VoidCallback? onPreparedShows;

  /// Null where no prepared show can be taken back from the mixer.
  final VoidCallback? onUndoPrepared;

  /// Runs before a snapshot step, which can change what is under a finger.
  final VoidCallback onSteps;

  const U4ScenesPage(
      {super.key,
      required this.store,
      required this.onSteps,
      this.onOpenSceneFile,
      this.onPreparedShows,
      this.onUndoPrepared});

  @override
  State<U4ScenesPage> createState() => _U4ScenesPageState();
}

class _U4ScenesPageState extends State<U4ScenesPage> {
  bool _stepsShown = false;
  bool? _localTab;

  Future<void> _confirm({
    required String title,
    required String body,
    required String label,
    required VoidCallback action,
    bool danger = false,
  }) async {
    final store = widget.store;
    if (store.busy || !store.online) return;
    final captured = store.actionContext;
    final ok = await showConsoleConfirmation(context,
        title: title, message: body, confirmLabel: label, danger: danger);
    if (!mounted || !identical(store, widget.store) || ok != true) return;
    if (store.validateActionContext(captured)) action();
  }

  bool get _ready =>
      widget.store.online && !widget.store.busy && !widget.store.nativeBusy;

  Future<String?> _name(String title, String verb,
      {String initial = '', bool typeOver = false}) async {
    final store = widget.store;
    if (!_ready) return null;
    final captured = store.actionContext;
    final result = await showConsoleNameDialog(context,
        title: title,
        fieldLabel: 'Name',
        initialValue: initial,
        typeOver: typeOver,
        confirmLabel: verb);
    if (!mounted ||
        !identical(store, widget.store) ||
        result == null ||
        result.trim().isEmpty ||
        !store.validateActionContext(captured)) {
      return null;
    }
    return result.trim();
  }

  Future<void> _newShow() async {
    final store = widget.store;
    if (!_ready) return;
    final captured = store.actionContext;
    final made = await showConsoleDialog<({String show, String scene})>(context,
        builder: (_) => _NewShow(store.shows));
    if (made == null ||
        !mounted ||
        !identical(store, widget.store) ||
        !store.validateActionContext(captured)) {
      return;
    }
    store.captureShow(made.scene, inShow: made.show);
  }

  Future<void> _capture() async {
    final store = widget.store;
    final show = store.show;
    if (show == null) return _newShow();
    var number = store.showScenes.length + 1;
    while (store.showScenes.contains('Scene $number')) {
      number++;
    }
    final name = await _name('Save scene in “$show”', 'Save',
        initial: 'Scene $number', typeOver: true);
    if (name == null || !mounted) return;
    void save() => store.captureShow(name, inShow: show);
    if (store.captureWillOverwrite(name, inShow: show)) {
      await _confirm(
          title: 'Replace scene?',
          body: 'Overwrite “$name” in “$show”? This cannot be undone.',
          label: 'Replace',
          danger: true,
          action: save);
      return;
    }
    save();
  }

  Future<void> _chooseShow(BuildContext anchor) async {
    final store = widget.store;
    if (!store.canBrowseShows) return;
    final captured = store.actionContext;
    final shows = List<String>.unmodifiable(store.shows);
    final canCreate = _ready;
    final emptyShow = store.canDeleteEmptyShow ? store.show : null;
    final index = await showAnchoredMenu<int>(anchor, [
      for (var i = 0; i < shows.length; i++)
        PopupMenuItem(
            value: i,
            child: Row(children: [
              Expanded(
                  child: ConsoleShrink(child: Text(shows[i],
                      maxLines: 1, overflow: TextOverflow.ellipsis))),
              if (store.show == shows[i])
                const Icon(Icons.check, size: 18),
            ])),
      if (canCreate) ...[
        const PopupMenuDivider(),
        const PopupMenuItem(value: -1, child: Text('New show')),
        if (emptyShow != null)
          PopupMenuItem(value: -2, child: Text('Delete empty show',
              style: TextStyle(color: ConsolePalette.of(context).readable(ConsolePalette.of(context).mute)))),
      ],
    ]);
    if (!mounted || index == null || !identical(widget.store, store)) return;
    if (index == -2 && emptyShow != null) {
      if (!store.validateActionContext(captured) ||
          !store.canDeleteEmptyShow || store.show != emptyShow) {
        return;
      }
      await _confirm(
          title: 'Delete empty show?',
          body: 'Remove “$emptyShow” from this library.',
          label: 'Delete',
          danger: true,
          action: () => store.deleteEmptyShow(emptyShow, captured));
    } else if (index == -1) {
      if (!canCreate || !store.validateActionContext(captured)) return;
      await _newShow();
    } else if (index >= 0 && index < shows.length) {
      store.selectShow(shows[index], captured);
    }
  }

  Future<void> _recall(String name, SceneEntryVm? entry) {
    final store = widget.store;
    return _confirm(
        title: recallTitle(entry == null
            ? sceneTarget(name, store.show)
            : snapshotTarget(entry.number, name)),
        body: store.recallNote(entry == null ? store.show : null),
        label: recallLabel,
        action: () => entry == null
            ? store.recallShow(name)
            : store.recall(entry.number));
  }

  Future<void> _actions(BuildContext anchor, String name, Object captured,
      {SceneEntryVm? entry}) async {
    final store = widget.store;
    if (!_ready || !store.validateActionContext(captured)) return;
    final unavailable = store.fullRecallUnavailable;
    final choice = await showAnchoredMenu<String>(anchor, [
      if (store.canRecall)
        PopupMenuItem(
          enabled: unavailable == null,
          value: 'recall',
          child: Text(unavailable != null
              ? 'Recall · $unavailable'
              : entry == null ? 'Recall scene' : 'Recall snapshot')),
      if (store.selectiveRecallOffered && store.canRecall)
        const PopupMenuItem(
            value: 'inputs', child: Text('Selective recall…')),
      if (entry == null &&
          store.showOrderSupported &&
          store.showScenes.length > 1)
        const PopupMenuItem(value: 'move', child: Text('Move…')),
      if (entry != null)
        const PopupMenuItem(value: 'rename', child: Text('Rename')),
      PopupMenuItem(
          value: 'delete',
          child: Text('Delete',
              style: TextStyle(color: ConsolePalette.of(context).readable(ConsolePalette.of(context).mute)))),
    ]);
    if (!mounted ||
        choice == null ||
        !identical(store, widget.store) ||
        !store.validateActionContext(captured)) {
      return;
    }
    final target = entry == null
        ? sceneTarget(name, store.show)
        : snapshotTarget(entry.number, name);
    switch (choice) {
      case 'inputs':
        await showSelectiveRecall(
          context,
          scene: entry == null && store.show == name ? name : target,
          load: () => store.sceneControls(name, captured, number: entry?.number),
          visible: () => mounted && identical(widget.store, store),
        );
      case 'recall':
        await _recall(name, entry);
      case 'move':
        if (entry != null || !anchor.mounted) return;
        final order = List<String>.unmodifiable(store.showScenes);
        final from = order.indexOf(name);
        if (from < 0) return;
        final to = await showAnchoredPopover<int>(
            anchor, (_) => _ScenePositionPicker(order: order, from: from));
        if (mounted && identical(widget.store, store) && to != null) {
          store.moveScene(name, to, captured);
        }
      case 'rename':
        if (entry == null) return;
        final slot = _slotNumber(entry.number);
        final text = await _name('Rename snapshot $slot', 'Rename', initial: name);
        if (text != null && text != name) store.rename(entry.number, text);
      case 'delete':
        await _confirm(
            title: 'Delete $target?',
            body: 'This cannot be undone.',
            label: 'Delete',
            danger: true,
            action: () => entry == null
                ? store.deleteShow(name)
                : store.remove(entry.number));
    }
  }

  Future<void> _clear() async {
    final count = widget.store.entries.length;
    if (count == 0) return;
    await _confirm(
        title: count == 1
            ? 'Delete 1 local snapshot?'
            : 'Delete all $count local snapshots?',
        body: 'Shows are kept. This cannot be undone.',
        label: count == 1 ? 'Delete' : 'Delete all',
        danger: true,
        action: widget.store.clearAll);
  }

  /// One of the two keys through the open show, with the name of its scene.
  Widget _step(String label, IconData icon, String end, String? name) {
    final store = widget.store;
    final can = name != null && _ready && store.fullRecallUnavailable == null;
    final p = ConsolePalette.of(context);
    Widget line(String text, double size, FontWeight weight) => ConsoleFitText(
        [text],
        leastSize: AppDesign.microText,
        style: AppDesign.text(
            size: size, weight: weight, height: AppDesign.lineHeight));
    return ConsoleKey(
        label: '$label ${name ?? end}',
        height: AppDesign.touchTarget + AppDesign.spaceSm,
        expand: true,
        horizontalPadding: AppDesign.spaceSm,
        foreground: can ? null : p.disabledText,
        unavailableReason: name == null
            ? end
            : store.heldReason ?? store.fullRecallUnavailable,
        onPressed: can
            ? () => _confirm(
                title: recallTitle(sceneTarget(name, store.show)),
                body: store.recallNote(store.show),
                label: recallLabel,
                action: () => store.recallShow(name))
            : null,
        glyph: Row(spacing: AppDesign.spaceSm, children: [
          Icon(icon, size: AppDesign.iconSize),
          Expanded(
              child: Column(mainAxisSize: MainAxisSize.min, children: [
            line(label, AppDesign.minorText, FontWeight.w500),
            line(name ?? end, AppDesign.body, FontWeight.w600),
          ])),
        ]));
  }

  /// How long the levels take, where the mixer can do that.
  List<Widget> get _fade {
    final store = widget.store;
    final fade = store.fadeMs;
    return [
      if (fade != null && store.showRecall)
        ConsoleSelectRow<int>(
            section: false,
            label: 'Fade',
            value: fade,
            options: recallFades,
            onChanged: _ready ? store.setFade : null),
    ];
  }

  Future<void> _protect() async {
    final store = widget.store;
    final show = store.protectedShow;
    if (show == null) return;
    final strips = store.protectable;
    final changes = await showConsoleDialog<Map<String, bool>>(context,
        builder: (_) => _ProtectedStrips(strips));
    if (changes == null ||
        changes.isEmpty ||
        !mounted ||
        !identical(store, widget.store)) {
      return;
    }
    store.protect(changes, show);
  }

  /// What recalls from the open show leave as it is.
  List<Widget> get _protected {
    final store = widget.store;
    if (!store.showRecall) return const [];
    final strips = store.protectable;
    if (strips.isEmpty) return const [];
    final count = strips.where((strip) => strip.chosen).length;
    return [
      ConsoleNavigationTile(
          label: count == 0
              ? 'Protected channels'
              : 'Protected channels · $count',
          leading: const Icon(Icons.shield_outlined),
          onTap: _ready ? _protect : null),
    ];
  }

  /// In the place of the first row of an empty list.
  Widget _none(BuildContext context, String text) => Container(
      height: ConsoleSectionRow.heightOf(context),
      padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
      alignment: Alignment.centerLeft,
      child: ConsoleText(text, tone: ConsoleTextTone.muted));

  Widget _row(BuildContext context, String name, Object captured,
      {SceneEntryVm? entry, int? position}) {
    final palette = ConsolePalette.of(context);
    final active = entry == null
        ? widget.store.lastScene == name
        : entry.current;
    final store = widget.store;
    // A tap asks to recall it. Everything else is behind the dots.
    final recalls = store.showLibraryActions &&
        store.canRecall &&
        store.fullRecallUnavailable == null;
    return Ink(
        height: ConsoleSectionRow.heightOf(context),
        color: active ? palette.selected : null,
        child: Row(children: [
          Expanded(child: Builder(
        builder: (anchor) => Semantics(
          button: _ready,
          enabled: _ready,
          hint: recalls ? 'Recall' : null,
          child: InkWell(
            onTap: !_ready
                ? null
                : recalls
                ? () {
                    if (store.validateActionContext(captured)) {
                      _recall(name, entry);
                    }
                  }
                : () => _actions(anchor, name, captured, entry: entry),
            child: Container(
                height: ConsoleSectionRow.heightOf(context),
                padding: const EdgeInsets.only(left: AppDesign.spaceMd),
                child: Row(children: [
                  if (entry != null)
                    Text(_slotNumber(entry.number),
                        style: _numberStyle(
                            active ? palette.accent : palette.mutedText))
                  else if (position != null)
                    Text(position.toString().padLeft(2, '0'),
                        style: _numberStyle(
                            active ? palette.accent : palette.mutedText))
                  else
                    Icon(Icons.layers_outlined,
                        size: AppDesign.iconSize, color: palette.mutedText),
                  const SizedBox(width: AppDesign.spaceMd),
                  Expanded(
                      child: ConsoleShrink(child: Text(name,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: AppDesign.text(
                              color:
                                  _ready || !widget.store.showLibraryActions
                                  ? palette.text
                                  : palette.disabledText,
                              weight: FontWeight.w500)))),
                  if (active)
                    Icon(Icons.check,
                        color: palette.accent,
                        semanticLabel: entry == null
                            ? 'Last recalled scene'
                            : 'Current snapshot',
                        size: AppDesign.iconSize),
                ])))))),
          if (store.showLibraryActions)
            Builder(
                builder: (anchor) => ConsoleIconButton(
                    label: 'More for $name',
                    onPressed: _ready
                        ? () => _actions(anchor, name, captured, entry: entry)
                        : null,
                    child: Icon(Icons.more_horiz, color: palette.mutedText)))
          else
            const SizedBox(width: AppDesign.spaceMd),
        ]));
  }

  /// The name of the library, what is chosen in it and what it offers.
  Widget _head(String title,
      {required bool named, List<Widget> children = const []}) {
    final note = widget.store.libraryDescription;
    return Padding(
      padding: AppDesign.panelPadding,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: AppDesign.spaceSm,
        children: [
          if (named)
            ConsoleGroupTitle(title, note: note)
          else if (note != null)
            ConsoleText(note,
                role: ConsoleTextRole.smallLabel,
                tone: ConsoleTextTone.muted),
          ...children,
        ],
      ),
    );
  }

  Widget _shows(BuildContext context, {bool named = true}) {
    final store = widget.store;
    final shows = store.shows;
    final choose = store.canBrowseShows && (_ready || shows.length > 1);
    final scenes = store.showScenes;
    final ordered = store.showOrderSupported;
    final captured = store.actionContext;
    return _list(
      id: ('shows', store.show),
      count: math.max(1, scenes.length),
      item: (index) => scenes.isEmpty
          ? _none(context, 'No scenes yet. Each keeps the whole mix.')
          : _row(context, scenes[index], captured,
                position: ordered ? index + 1 : null),
      header: _head('Shows', named: named, children: [
        Builder(
            builder: (anchor) => ConsoleChoiceRow(
                label: 'Show',
                value: store.show ??
                    (shows.isEmpty ? 'No shows' : 'Choose show'),
                unavailableReason: shows.isEmpty ? null : store.heldReason,
                onTap: choose ? () => _chooseShow(anchor) : null)),
        if (store.showRecall)
          ConsoleKeys(fill: true, columns: 2, children: [
            _step('Previous', Icons.skip_previous, 'Start of show',
                store.previousScene),
            _step('Next', Icons.skip_next, 'End of show', store.nextScene),
          ]),
        ..._fade,
        ..._protected,
        if (store.showLibraryActions ||
            widget.onOpenSceneFile != null ||
            widget.onPreparedShows != null)
          ConsoleKeys(fill: true, children: [
            if (store.showLibraryActions)
              ConsoleKey(
                  label: store.show == null ? 'New show' : 'Save scene',
                  icon: Icons.add,
                  expand: true,
                  unavailableReason: store.heldReason,
                  onPressed: _ready ? () => _capture() : null),
            if (widget.onOpenSceneFile != null)
              ConsoleKey(
                  label: 'Open file',
                  semanticLabel: 'Open scene or preset',
                  icon: Icons.folder_open_outlined,
                  expand: true,
                  unavailableReason: store.heldReason,
                  onPressed: store.busy ? null : widget.onOpenSceneFile),
            if (widget.onPreparedShows != null)
              ConsoleKey(
                  label: 'Prepared shows',
                  icon: Icons.edit_calendar_outlined,
                  expand: true,
                  unavailableReason: store.heldReason,
                  onPressed: store.busy ? null : widget.onPreparedShows),
            if (widget.onUndoPrepared != null)
              ConsoleKey(
                  label: 'Undo prepared show',
                  icon: Icons.undo,
                  expand: true,
                  unavailableReason: store.heldReason,
                  onPressed: store.busy ? null : widget.onUndoPrepared),
          ]),
      ]),
    );
  }

  Widget _snapshots(BuildContext context, {bool named = true}) {
    final store = widget.store;
    final entries = store.entries;
    final captured = store.actionContext;
    Future<void> save() async {
      final name = await _name('Save local snapshot', 'Save');
      if (name != null) store.save(name);
    }

    return _list(
      id: 'snapshots',
      count: math.max(1, entries.length),
      item: (index) => entries.isEmpty
          ? _none(context, 'No snapshots yet')
          : _row(context, entries[index].name, captured,
                entry: entries[index]),
      header: _head('Local snapshots', named: named, children: [
        // Beside the shows it is there once.
        if (!named) ..._fade,
        if (store.showLibraryActions)
          ConsoleKeys(fill: true, children: [
            ConsoleKey(
                label: 'Save snapshot',
                icon: Icons.add,
                expand: true,
                unavailableReason: store.heldReason,
                onPressed: _ready ? save : null),
            ConsoleKey(
                label: 'Delete all',
                icon: Icons.delete_outline,
                expand: true,
                unavailableReason: entries.isEmpty
                    ? 'No snapshots yet'
                    : store.heldReason,
                onPressed: _ready && entries.isNotEmpty ? _clear : null),
          ]),
      ]),
    );
  }

  // Capture the library revision alongside the list. A delayed builder
  // must never pair an old item with a newer recall authorization.
  Widget _list({
    required Object id,
    required Widget header,
    required int count,
    required Widget Function(int index) item,
  }) => Align(
      alignment: Alignment.topCenter,
      child: ConsoleSections(children: [
        // As tall as its rows, up to the height of the page.
        Flexible(
            child: ListView.separated(
                key: PageStorageKey((widget.store, id)),
                primary: false,
                shrinkWrap: true,
                padding: EdgeInsets.zero,
                itemCount: count + 1,
                separatorBuilder: (context, _) => ColoredBox(
                    color: ConsolePalette.of(context).line,
                    child: const SizedBox(height: 1)),
                itemBuilder: (context, index) =>
                    index == 0 ? header : item(index - 1))),
      ]));

  Widget _libraries(BuildContext context) => LayoutBuilder(
      builder: (context, box) {
        if (box.maxWidth >= AppDesign.phoneBreakpoint) {
          return Row(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
            Expanded(child: _shows(context)),
            const SizedBox(width: AppDesign.spaceMd),
            Expanded(child: _snapshots(context)),
          ]);
        }
        // Chosen once there is something in either, and not again when one of
        // them is read later.
        if (widget.store.shows.isNotEmpty || widget.store.entries.isNotEmpty) {
          _localTab ??= widget.store.shows.isEmpty;
        }
        final snapshots = _localTab ?? false;
        Widget choice(String name, int count, bool local) => Expanded(
            child: _LibraryChoice(
                name: name,
                count: count,
                selected: local == snapshots,
                onTap: () => setState(() => _localTab = local)));
        return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          Row(spacing: AppDesign.spaceMd, children: [
            choice('Shows', widget.store.shows.length, false),
            choice('Local snapshots', widget.store.entries.length, true),
          ]),
          const SizedBox(height: AppDesign.spaceMd),
          Expanded(
              child: snapshots
                  ? _snapshots(context, named: false)
                  : _shows(context, named: false)),
        ]);
      });

  Widget _mixer(BuildContext context) {
    final store = widget.store;
    final passive = store.nativeSnapshots;
    final steps = snapshotStepShortcut(context, store, widget.onSteps);
    // Without a link it is not known, so what was there stays.
    if (store.nativeEndpoint != null) _stepsShown = steps != null;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceMd,
      children: [
        NativeLibrarySection(
            store: store, steps: steps, showSteps: _stepsShown),
        if (passive.supported &&
            (passive.error != null ||
                passive.slots.isNotEmpty ||
                passive.status == NativeSnapshotsStatus.ready))
          _NativeSnapshotsSection(view: passive),
      ],
    );
  }

  /// The mixer as tall as it is, and the libraries in the rest of the page.
  /// Where that is too little for a list, the page scrolls as a whole.
  Widget _page(BuildContext context) {
    final store = widget.store;
    return CustomScrollView(primary: false, slivers: [
      SliverToBoxAdapter(child: _mixer(context)),
      SliverToBoxAdapter(
          child: SizedBox(
              height: AppDesign.spaceMd,
              child: Center(
                  child: ConsoleBusyBar(
                      busy: store.busy &&
                          !store.nativeBusy &&
                          store.recallNotice?.pending != true)))),
      SliverLayoutBuilder(
          builder: (context, page) => SliverToBoxAdapter(
              child: SizedBox(
                  height: math.max(
                      _leastLibrary,
                      page.viewportMainAxisExtent -
                          page.precedingScrollExtent),
                  child: _libraries(context)))),
    ]);
  }

  /// The title, its keys and a few rows of a list.
  static const _leastLibrary = AppDesign.touchTarget * 7;

  @override
  Widget build(BuildContext context) => Scaffold(
      resizeToAvoidBottomInset: false,
      backgroundColor: ConsolePalette.of(context).page,
      body: SafeArea(
          child: ListenableBuilder(
              listenable: widget.store,
              builder: (context, _) {
                return Center(
                  child: ConstrainedBox(
                      constraints: const BoxConstraints(maxWidth: 1080),
                      child: Padding(
                          padding: const EdgeInsets.all(AppDesign.spaceMd),
                          child: ConsoleMoreBelow(
                              surface: ConsolePalette.of(context).page,
                              child: _page(context)))));
              })));
}

/// One of the two libraries, where the page has room for one at a time.
class _LibraryChoice extends StatelessWidget {
  final String name;
  final int count;
  final bool selected;
  final VoidCallback onTap;
  const _LibraryChoice({
    required this.name,
    required this.count,
    required this.selected,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) => Semantics(
      button: true,
      selected: selected,
      label: '$name, $count',
      excludeSemantics: true,
      onTap: onTap,
      child: ConsoleSections(selected: selected, children: [
        InkWell(
            onTap: onTap,
            child: Padding(
                padding: AppDesign.panelPadding,
                child: Row(spacing: AppDesign.spaceSm, children: [
                  Expanded(
                      child: ConsoleShrink(child: ConsoleText(name,
                          role: ConsoleTextRole.controlLabel,
                          weight: FontWeight.w600,
                          tone: selected
                              ? ConsoleTextTone.normal
                              : ConsoleTextTone.muted,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis))),
                  ConsoleText('$count',
                      role: ConsoleTextRole.controlLabel,
                      tone: ConsoleTextTone.muted),
                ]))),
      ]));
}

/// Full recall can outlive its page. The shell keeps Stop and any uncertain
/// result visible even while the operator returns to the mixer.
class SceneRecallBar extends StatelessWidget {
  const SceneRecallBar({super.key, required this.store, required this.showSuccess});

  final ScenesStore store;
  final bool showSuccess;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
      listenable: store,
      builder: (context, _) {
        final notice = store.recallNotice;
        if (notice == null || (!notice.pending && !notice.warning && !showSuccess)) {
          return const SizedBox.shrink();
        }
        final p = ConsolePalette.of(context);
        final text = SingleChildScrollView(
            key: ValueKey(notice.text),
            primary: false,
            padding: const EdgeInsets.symmetric(vertical: AppDesign.spaceXs),
            child: Semantics(
                liveRegion: true,
                child: ConsoleText(notice.text,
                    role: ConsoleTextRole.smallLabel)));
        Widget action({bool narrow = false}) => notice.pending
            ? ConsoleButton(
                variant: ConsoleButtonVariant.quiet,
                onPressed: store.canStopRecall ? store.stopRecall : null,
                icon: narrow ? null : Icons.stop,
                label: 'Stop recall')
            : ConsoleIconButton(
                label: 'Dismiss recall result',
                onPressed: store.dismissRecallNotice,
                child: const Icon(Icons.close));
        return ColoredBox(
            color: notice.warning
                ? Color.alphaBlend(p.amber.withValues(alpha: .16), p.panel)
                : p.panel,
            child: Stack(alignment: Alignment.center, children: [
              LayoutBuilder(builder: (context, box) {
                // In the sidebar of a phone on its side.
                if (box.maxWidth < AppDesign.touchTarget * 5) {
                  return Column(children: [
                    Expanded(
                        child: Padding(
                            padding: const EdgeInsets.symmetric(
                                horizontal: AppDesign.spaceXs),
                            child: text)),
                    action(narrow: true),
                  ]);
                }
                return Row(children: [
                  const SizedBox(width: AppDesign.spaceMd),
                  Expanded(
                      child: ConstrainedBox(
                          constraints: BoxConstraints(
                              maxHeight: MediaQuery.sizeOf(context).height * .2),
                          child: text)),
                  action(),
                ]);
              }),
              if (notice.pending)
                const Positioned(
                    left: 0,
                    right: 0,
                    bottom: 0,
                    child: LinearProgressIndicator(minHeight: 2)),
            ]));
      });
}

/// The name of a new show and of its first scene.
class _NewShow extends StatefulWidget {
  final List<String> taken;
  const _NewShow(this.taken);

  @override
  State<_NewShow> createState() => _NewShowState();
}

class _NewShowState extends State<_NewShow> {
  static const _first = 'Scene 1';
  final _show = TextEditingController();
  final _scene = TextEditingController(text: _first);
  final _sceneFocus = FocusNode();
  String? _error;

  @override
  void initState() {
    super.initState();
    _sceneFocus.addListener(_typeOver);
  }

  @override
  void dispose() {
    _show.dispose();
    _scene.dispose();
    _sceneFocus.dispose();
    super.dispose();
  }

  /// The first letter replaces the name that is there.
  void _typeOver() {
    if (!_sceneFocus.hasFocus || _scene.text != _first) return;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      _scene.selection = const TextSelection(
          baseOffset: 0, extentOffset: _first.length);
    });
  }

  void _submit() {
    final show = _show.text.trim(), scene = _scene.text.trim();
    final error = show.isEmpty
        ? 'Enter a name.'
        : widget.taken.contains(show)
        ? 'This name is taken.'
        : null;
    if (error != null) return setState(() => _error = error);
    Navigator.pop(
        context, (show: show, scene: scene.isEmpty ? _first : scene));
  }

  @override
  Widget build(BuildContext context) => ConsoleDialog(
      title: 'New show',
      content: SizedBox(
          width: AppDesign.dialogMaxWidth,
          child: Column(mainAxisSize: MainAxisSize.min, children: [
            TextField(
                controller: _show,
                autofocus: true,
                decoration: InputDecoration(
                    labelText: 'Show',
                    // Keeps the room of the error.
                    helperText: ' ',
                    errorText: _error),
                onChanged: (_) {
                  if (_error != null) setState(() => _error = null);
                },
                onEditingComplete: _submit),
            TextField(
                controller: _scene,
                focusNode: _sceneFocus,
                decoration: const InputDecoration(labelText: 'First scene'),
                onEditingComplete: _submit),
          ])),
      actions: consoleDialogActions(context,
          confirmLabel: 'Save', onConfirm: _submit));
}

/// Every channel and mix, to choose what recalls from a show leave alone.
class _ProtectedStrips extends StatefulWidget {
  final List<ProtectedStrip> strips;
  const _ProtectedStrips(this.strips);

  @override
  State<_ProtectedStrips> createState() => _ProtectedStripsState();
}

class _ProtectedStripsState extends State<_ProtectedStrips> {
  late final _chosen = {
    for (final strip in widget.strips)
      if (strip.chosen) ...strip.keys,
  };

  /// The chosen ones first. Nothing moves while it is open.
  late final _rows = [
    for (final chosen in const [true, false])
      for (final strip in widget.strips)
        if (strip.chosen == chosen) strip,
  ];

  @override
  Widget build(BuildContext context) => ConsoleDialog(
      title: 'Not changed by a recall',
      content: ConsoleSections(children: [
        for (final strip in _rows)
          ConsoleCheckRow(
              label: strip.label,
              checked: _chosen.contains(strip.keys.first),
              onTap: () => setState(() =>
                  _chosen.contains(strip.keys.first)
                      ? _chosen.removeAll(strip.keys)
                      : _chosen.addAll(strip.keys))),
      ]),
      actions: consoleDialogActions(context,
          confirmLabel: 'Save',
          onConfirm: () => Navigator.pop(context, {
                for (final strip in widget.strips)
                  if (_chosen.contains(strip.keys.first) != strip.chosen)
                    for (final key in strip.keys) key: !strip.chosen,
              })));
}

class _ScenePositionPicker extends StatefulWidget {
  final List<String> order;
  final int from;
  const _ScenePositionPicker({required this.order, required this.from});

  @override
  State<_ScenePositionPicker> createState() => _ScenePositionPickerState();
}

class _ScenePositionPickerState extends State<_ScenePositionPicker> {
  static const _height = 48.0;
  ScrollController? _scroll;

  @override
  void dispose() {
    _scroll?.dispose();
    super.dispose();
  }

  Widget _position(BuildContext context, int index) {
    final palette = ConsolePalette.of(context);
    final current = index == widget.from;
    final name = widget.order[index];
    final label = current
        ? name
        : index < widget.from
            ? 'Before $name'
            : 'After $name';
    return Semantics(
        selected: current,
        button: !current,
        child: InkWell(
            onTap: current ? null : () => Navigator.pop(context, index),
            child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
                child: Row(children: [
                  Text((index + 1).toString().padLeft(2, '0'),
                      style: _numberStyle(palette.mutedText)),
                  const SizedBox(width: AppDesign.spaceMd),
                  Expanded(
                      child: ConsoleShrink(child: Text(label,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                              color: current ? palette.accent : palette.text)))),
                  if (current)
                    Icon(Icons.check, size: 18, color: palette.accent),
                ]))));
  }

  @override
  Widget build(BuildContext context) {
    final count = widget.order.length;
    return ConstrainedBox(
        constraints: const BoxConstraints(maxHeight: 7 * _height),
        child: Column(mainAxisSize: MainAxisSize.min, children: [
          Padding(
              padding: AppDesign.panelPadding,
              child: ConsoleShrink(child: Text('Move “${widget.order[widget.from]}”',
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: AppDesign.text(
                      color: ConsolePalette.of(context).text,
                      weight: FontWeight.w600)))),
          Flexible(child: LayoutBuilder(builder: (context, box) {
            final visible = (box.maxHeight / _height).floor().clamp(1, count);
            final start = (widget.from - visible ~/ 2).clamp(0, count - visible);
            _scroll ??= ScrollController(initialScrollOffset: start * _height);
            return ListView.builder(
                controller: _scroll,
                shrinkWrap: true,
                padding: EdgeInsets.zero,
                itemExtent: _height,
                itemCount: count,
                itemBuilder: _position);
          })),
        ]));
  }
}

class _NativeSnapshotsSection extends StatelessWidget {
  final NativeSnapshotsVm view;

  const _NativeSnapshotsSection({required this.view});

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final message = switch (view.status) {
      NativeSnapshotsStatus.unknown => 'Snapshot support not reported',
      NativeSnapshotsStatus.unsupported => view.driver == 'sim'
          ? 'Unavailable in simulator'
          : 'Snapshot reports unsupported',
      NativeSnapshotsStatus.unavailable => 'Unavailable while disconnected',
      NativeSnapshotsStatus.loading =>
        view.slots.isEmpty ? 'Loading mixer snapshots…' : null,
      NativeSnapshotsStatus.ready =>
        view.complete ? null : 'Observed slots (partial)',
    };
    // The list that was read stays while it is read again.
    final ready = view.status == NativeSnapshotsStatus.ready ||
        view.slots.isNotEmpty;
    final current = view.current;
    Widget line(String text) => Padding(
        padding: const EdgeInsets.symmetric(
            horizontal: AppDesign.spaceMd, vertical: AppDesign.spaceSm),
        child: Text(text,
            style: AppDesign.text(
                size: AppDesign.caption, color: palette.mutedText)));
    return ConsoleSections(children: [
      Padding(
          padding: AppDesign.panelPadding,
          child: ConsoleGroupTitle('Reported slots',
              note: view.error ?? message)),
      if (ready) ...[
        if (view.slots.isEmpty)
          line(view.complete
              ? 'No snapshots stored in the mixer'
              : 'No slot names reported yet.'),
        if (current != null && !view.slots.any((slot) => slot.slot == current))
          line('Last reported slot $current'),
        for (final slot in view.slots)
          SizedBox(
              height: ConsoleSectionRow.heightOf(context),
              child: Row(children: [
                const SizedBox(width: AppDesign.spaceMd),
                SizedBox(
                    width: AppDesign.space2xl,
                    child: Text('${slot.slot}',
                        style: TextStyle(color: palette.mutedText))),
                Expanded(
                    child: ConsoleShrink(child: Text(
                        slot.name.trim().isEmpty
                            ? 'Name not reported'
                            : slot.name,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(color: palette.text)))),
                if (slot.slot == current)
                  Icon(Icons.check,
                      color: palette.accent,
                      semanticLabel: 'Last reported slot',
                      size: AppDesign.iconSize),
                const SizedBox(width: AppDesign.spaceMd),
              ])),
      ],
    ]);
  }
}

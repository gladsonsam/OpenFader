// Snapshot library plus named show capture and recall.
// Local transactions and guarded provider operations keep separate authorities.
// Screens stay constructor-injected so Area A can implement the store.
import 'dart:math' as math;
import 'package:material_ui/material_ui.dart';

import '../engine.dart' show NativeSnapshotsVm, NativeSnapshotsStatus;
import '../core/scenes_store.dart';
import '../mixer/components/layer_action_review.dart';
import '../widgets/bar_progress.dart';
import '../widgets/native_library.dart';
import '../ui/console.dart';

String _slotNumber(int number) => number.toString().padLeft(3, '0');

/// Digits of one width, so that the names after them start at one place.
TextStyle _numberStyle(Color color) => AppDesign.text(
    color: color, features: const [FontFeature.tabularFigures()]);

/// What can be done with prepared shows. Null without a mixer to put them on,
/// or with nothing to undo.
typedef PreparedAccess = ({VoidCallback? onOpen, VoidCallback? onUndo});

class U4ScenesPage extends StatefulWidget {
  final ScenesStore store;
  final VoidCallback? onOpenSceneFile;

  /// Null where this mixer cannot be prepared without a connection.
  final PreparedAccess? prepared;

  /// Runs before a snapshot step, which can change what is under a finger.
  final VoidCallback onSteps;

  const U4ScenesPage(
      {super.key,
      required this.store,
      required this.onSteps,
      this.onOpenSceneFile,
      this.prepared});

  @override
  State<U4ScenesPage> createState() => _U4ScenesPageState();
}

class _U4ScenesPageState extends State<U4ScenesPage> {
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

  /// [leave] closes the panel it was asked in, as Stop is on the page.
  Future<void> _recall(String name, SceneEntryVm? entry,
      {VoidCallback? leave}) {
    final store = widget.store;
    return _confirm(
        title: recallTitle(entry == null
            ? sceneTarget(name, store.show)
            : snapshotTarget(entry.number, name)),
        body: store.recallNote(entry == null ? store.show : null),
        label: recallLabel,
        action: () {
          leave?.call();
          entry == null ? store.recallShow(name) : store.recall(entry.number);
        });
  }

  Future<void> _actions(BuildContext anchor, String name, Object captured,
      {SceneEntryVm? entry, VoidCallback? leave}) async {
    final store = widget.store;
    if (!mounted || !_ready || !store.validateActionContext(captured)) return;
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
        leave?.call();
        await showSelectiveRecall(
          context,
          scene: entry == null && store.show == name ? name : target,
          load: () => store.sceneControls(name, captured, number: entry?.number),
          visible: () => mounted && identical(widget.store, store),
          placeOf: store.placeOf,
        );
      case 'recall':
        await _recall(name, entry, leave: leave);
      case 'move':
        if (entry != null || !anchor.mounted) return;
        final order = List<String>.unmodifiable(store.showScenes);
        final from = order.indexOf(name);
        if (from < 0) return;
        final to = await showAnchoredPopover<int>(label: 'Move $name', 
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
  Widget _step(String label, IconData icon, String end, String? name,
      {double height = _stepHeight}) {
    final store = widget.store;
    final can = name != null && _ready && store.fullRecallUnavailable == null;
    final p = ConsolePalette.of(context);
    Widget line(String text, double size, FontWeight weight) => ConsoleFitText(
        [text],
        style: AppDesign.text(
            size: size, weight: weight, height: AppDesign.lineHeight));
    return ConsoleKey(
        label: '$label ${name ?? end}',
        height: height,
        expand: true,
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
              child: Column(
                  mainAxisSize: MainAxisSize.min,
                  spacing: AppDesign.spaceXs,
                  children: [
                line(label, AppDesign.caption, FontWeight.w500),
                line(name ?? end, AppDesign.controlLabel, FontWeight.w600),
              ])),
        ]));
  }

  static const _stepHeight = AppDesign.controlHeight + AppDesign.spaceLg;

  /// How long the levels take, where the mixer can do that.
  Future<void> _chooseFade(BuildContext anchor) async {
    final store = widget.store;
    final fade = store.fadeMs;
    final chosen = await showAnchoredMenu<int>(anchor, [
      for (final (ms, name) in recallFades)
        CheckedPopupMenuItem(
            value: ms, checked: ms == fade, child: Text(name)),
    ]);
    if (chosen == null ||
        !mounted ||
        !identical(store, widget.store) ||
        !_ready) {
      return;
    }
    store.setFade(chosen);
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

  Widget _row(BuildContext context, String name, Object captured,
      {SceneEntryVm? entry, int? position, VoidCallback? leave}) {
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
        height: ConsoleLinkRow.heightOf(context),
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
                      _recall(name, entry, leave: leave);
                    }
                  }
                : () => _actions(anchor, name, captured,
                    entry: entry, leave: leave),
            child: Container(
                height: ConsoleLinkRow.heightOf(context),
                padding: const EdgeInsets.only(left: AppDesign.spaceLg),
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
                              size: AppDesign.rowLabel,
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
                        ? () => _actions(anchor, name, captured,
                            entry: entry, leave: leave)
                        : null,
                    child: Icon(Icons.more_vert, color: palette.mutedText)))
          else
            const SizedBox(width: AppDesign.spaceMd),
        ]));
  }

  /// The list, as tall as its rows up to the height of its place, and [key]
  /// under its last one.
  // Capture the library revision alongside the list. A delayed builder
  // must never pair an old item with a newer recall authorization.
  Widget _list({
    required Object id,
    required int count,
    required IndexedWidgetBuilder item,
    Widget? key,
  }) =>
      ConsoleSections(children: [
        Flexible(
            child: ConsoleMoreBelow(
                surface: ConsolePalette.of(context).well,
                child: ListView.separated(
                    key: PageStorageKey((widget.store, id)),
                    primary: false,
                    shrinkWrap: true,
                    padding: EdgeInsets.zero,
                    itemCount: count,
                    separatorBuilder: (_, _) => const ConsoleSectionLine(),
                    itemBuilder: item))),
        ?key,
      ]);

  /// Why nothing is listed, while it is not known what there is.
  String? get _unread {
    final store = widget.store;
    return store.busy || store.shows.isNotEmpty || store.entries.isNotEmpty
        ? null
        : store.libraryProblem ?? store.heldReason;
  }

  /// The open show. A tap offers the others and a new one.
  Widget _showKey() {
    final store = widget.store;
    final shows = store.shows;
    final name = store.show ?? (shows.isNotEmpty
            ? 'Choose show'
            : _unread == null
            ? 'No shows'
            : 'Shows');
    final choose = store.canBrowseShows && (_ready || shows.length > 1);
    return Builder(
        builder: (anchor) => ConsoleTitleChoice(
            label: 'Show',
            value: name,
            unavailableReason: store.heldReason,
            onTap: choose ? () => _chooseShow(anchor) : null));
  }

  Widget _scenes(BuildContext context) {
    final store = widget.store;
    final scenes = store.showScenes;
    final closed = store.show == null && store.shows.isNotEmpty;
    if (scenes.isEmpty) {
      return ConsoleStatus(
          label: closed ? 'No show is open' : _unread ?? 'No scenes yet',
          icon: Icons.bookmarks_outlined,
          framed: false,
          action: !store.showLibraryActions
              ? null
              : Builder(
                  builder: (anchor) => ConsoleReasonTap(
                      reason: (closed ? store.canBrowseShows : _ready)
                          ? null
                          : store.heldReason,
                      child: ConsoleButton(
                          label: closed
                              ? 'Choose show'
                              : store.show == null
                              ? 'New show'
                              : 'Save scene',
                          variant: ConsoleButtonVariant.primary,
                          size: ConsoleButtonSize.large,
                          onPressed: closed
                              ? store.canBrowseShows
                                    ? () => _chooseShow(anchor)
                                    : null
                              : _ready
                              ? _capture
                              : null))));
    }
    final ordered = store.showOrderSupported;
    final captured = store.actionContext;
    return Align(
        alignment: Alignment.topCenter,
        child: _list(
            id: ('shows', store.show),
            count: scenes.length,
            item: (context, index) => _row(context, scenes[index], captured,
                position: ordered ? index + 1 : null),
            key: !store.showLibraryActions
                ? null
                : ConsoleKey(
                    label: 'Save scene',
                    icon: Icons.add,
                    section: true,
                    width: double.infinity,
                    height: ConsoleLinkRow.heightOf(context),
                    unavailableReason: store.heldReason,
                    onPressed: _ready ? _capture : null)));
  }

  /// The numbered saves of the whole mix, over the page.
  Future<void> _openSnapshots() {
    final store = widget.store;
    return showConsoleDialog<void>(context,
        builder: (panel) => ListenableBuilder(
            listenable: store,
            builder: (context, _) {
              final entries = store.entries;
              final captured = store.actionContext;
              void leave() {
                if (panel.mounted && ModalRoute.of(panel)?.isCurrent == true) {
                  Navigator.pop(panel);
                }
              }

              Future<void> save() async {
                final name = await _name('Save local snapshot', 'Save');
                if (name != null) store.save(name);
              }

              return ConsoleToolPanel(
                  title: 'Local snapshots',
                  header: ConsolePanelHeading('Local snapshots', more: [
                    if (store.showLibraryActions && entries.isNotEmpty)
                      _held('Delete all', Icons.delete_outline,
                          (_) => _clear()),
                  ]),
                  keys: [
                    if (store.showLibraryActions)
                      ConsoleKey(
                          label: 'Save snapshot',
                          icon: Icons.add,
                          expand: true,
                          unavailableReason: store.heldReason,
                          onPressed: _ready ? save : null),
                  ],
                  children: [
                    if (entries.isEmpty)
                      ConsolePanelNote(_unread ?? 'No snapshots yet')
                    else
                      Flexible(
                          child: _list(
                              id: 'snapshots',
                              count: entries.length,
                              item: (context, index) => _row(
                                  context, entries[index].name, captured,
                                  entry: entries[index], leave: leave))),
                  ]);
            }));
  }

  /// What is stored in the mixer itself, over the page.
  Future<void> _openMixer() {
    final store = widget.store;
    return showConsoleDialog<void>(context,
        builder: (_) => ListenableBuilder(
            listenable: store,
            builder: (context, _) {
              final passive = store.nativeSnapshots;
              return NativeLibraryPanel(
                  store: store,
                  reported: passive.supported &&
                          (passive.error != null ||
                              passive.slots.isNotEmpty ||
                              passive.status == NativeSnapshotsStatus.ready)
                      ? _NativeSnapshotsSection(view: passive)
                      : null);
            }));
  }

  /// Something in a menu that says why, where it cannot be done now.
  ConsoleMoreAction _held(
          String label, IconData icon, ValueChanged<BuildContext> run,
          {bool Function()? can}) =>
      ConsoleMoreAction(label, icon, (anchor) {
        if (!mounted) return;
        if (can?.call() ?? _ready) return run(anchor);
        showConsoleFeedback(
            context, widget.store.heldReason ?? 'Not possible now',
            problem: true);
      });

  List<ConsoleMoreAction> _more(BuildContext context) {
    final store = widget.store;
    final kept = store.showRecall ? store.protectable : const <ProtectedStrip>[];
    final count = kept.where((strip) => strip.chosen).length;
    return [
      if (store.showRecall && store.fadeMs != null)
        _held('Fade', Icons.timelapse, _chooseFade),
      if (kept.isNotEmpty)
        _held(count == 0 ? 'Protected channels' : 'Protected channels · $count',
            Icons.shield_outlined, (_) => _protect()),
      ConsoleMoreAction('Local snapshots', Icons.camera_alt_outlined,
          (_) => _openSnapshots()),
      ConsoleMoreAction(store.nativeLibrary?.label ?? 'Mixer snapshots',
          Icons.tune, (_) => _openMixer()),
      if (snapshotStepShortcut(context, store, widget.onSteps)
          case final steps?)
        ConsoleMoreAction('Snapshot steps', Icons.view_carousel_outlined,
            (_) => steps()),
      if (widget.prepared?.onOpen case final open?)
        _held('Prepared shows', Icons.edit_calendar_outlined, (_) => open(),
            can: () => store.heldReason == null),
      if (widget.prepared?.onUndo case final undo?)
        _held('Undo prepared show', Icons.undo, (_) => undo(),
            can: () => store.heldReason == null),
      if (widget.onOpenSceneFile case final open?)
        _held('Open file', Icons.folder_open_outlined, (_) => open(),
            can: () => !store.busy),
    ];
  }

  Widget _page(BuildContext context) {
    final store = widget.store;
    final low = AppDesign.landscapePhone(MediaQuery.sizeOf(context));
    // They stand still, whatever the list does.
    List<Widget> steps(double height) => [
          _step('Previous', Icons.skip_previous, 'Start of show',
              store.previousScene, height: height),
          _step('Next', Icons.skip_next, 'End of show', store.nextScene,
              height: height),
        ];
    final offered = store.showRecall && store.showScenes.isNotEmpty;
    final list = Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          ConsolePageRow(more: _more(context), child: _showKey()),
          if (store.libraryDescription case final note?)
            Padding(
                padding: const EdgeInsets.only(top: AppDesign.spaceXs),
                child: ConsoleText(note,
                    role: ConsoleTextRole.smallLabel,
                    tone: ConsoleTextTone.muted)),
          SizedBox(
              height: AppDesign.spaceMd,
              child: Center(
                  child: ConsoleBusyBar(
                      busy: store.busy &&
                          !store.nativeBusy &&
                          store.recallNotice?.pending != true))),
          Expanded(child: _scenes(context)),
        ]);
    if (!offered) return list;
    if (low) {
      return Row(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          spacing: AppDesign.spaceMd,
          children: [
            Expanded(flex: 2, child: list),
            Expanded(
                child: LayoutBuilder(
                    builder: (context, box) => Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        spacing: AppDesign.spaceMd,
                        children: steps(math.max(AppDesign.controlHeight,
                            (box.maxHeight - AppDesign.spaceMd) / 2))))),
          ]);
    }
    return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: AppDesign.spaceMd,
        children: [
          Expanded(child: list),
          Row(
              spacing: AppDesign.spaceMd,
              children: [
                for (final step in steps(math.max(
                    _stepHeight,
                    MediaQuery.textScalerOf(context).scale(_stepHeight))))
                  Expanded(child: step),
              ]),
        ]);
  }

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
                      constraints: BoxConstraints(
                          maxWidth: AppDesign.landscapePhone(
                                  MediaQuery.sizeOf(context))
                              ? double.infinity
                              : AppDesign.twoColumnBreakpoint),
                      child: Padding(
                          padding: const EdgeInsets.all(AppDesign.spaceMd),
                          child: _page(context))));
              })));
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
        return BarProgress(
            text: notice.text,
            pending: notice.pending,
            warning: notice.warning,
            action: (narrow) => notice.pending
                ? ConsoleButton(
                    variant: ConsoleButtonVariant.quiet,
                    onPressed: store.canStopRecall ? store.stopRecall : null,
                    icon: narrow ? null : Icons.stop,
                    label: 'Stop recall')
                : ConsoleIconButton(
                    label: 'Dismiss recall result',
                    onPressed: store.dismissRecallNotice,
                    child: const Icon(Icons.close)));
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
      content: SizedBox(
          width: AppDesign.dialogMaxWidth,
          child: ConsoleSections(children: [
            for (final strip in _rows)
              ConsoleCheckRow(
                  label: strip.label,
                  checked: _chosen.contains(strip.keys.first),
                  onTap: () => setState(() =>
                      _chosen.contains(strip.keys.first)
                          ? _chosen.removeAll(strip.keys)
                          : _chosen.addAll(strip.keys))),
          ])),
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
  double get _height => math.max(
      AppDesign.controlHeight, ConsoleSectionRow.heightOf(context));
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
                    Icon(Icons.check,
                        size: AppDesign.iconSize, color: palette.accent),
                ]))));
  }

  @override
  Widget build(BuildContext context) {
    final count = widget.order.length;
    return ConstrainedBox(
        constraints: BoxConstraints(maxHeight: 7 * _height),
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
      NativeSnapshotsStatus.unknown => 'Snapshots not known yet',
      NativeSnapshotsStatus.unsupported => view.driver == 'sim'
          ? 'Not available without a mixer'
          : 'Snapshots not offered by this mixer',
      NativeSnapshotsStatus.unavailable => 'Connect a mixer first',
      NativeSnapshotsStatus.loading =>
        view.slots.isEmpty ? 'Loading mixer snapshots…' : null,
      NativeSnapshotsStatus.ready =>
        view.complete ? null : 'Slots seen so far',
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
              : 'The mixer has not sent any names yet.'),
        if (current != null && !view.slots.any((slot) => slot.slot == current))
          line('Last slot $current'),
        for (final slot in view.slots)
          SizedBox(
              height: ConsoleSectionRow.heightOf(context),
              child: Row(children: [
                const SizedBox(width: AppDesign.spaceMd),
                SizedBox(
                    width: MediaQuery.textScalerOf(context)
                        .scale(AppDesign.space2xl),
                    child: Text('${slot.slot}',
                        maxLines: 1,
                        style: TextStyle(color: palette.mutedText))),
                Expanded(
                    child: ConsoleShrink(child: Text(
                        slot.name.trim().isEmpty
                            ? 'No name'
                            : slot.name,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(color: palette.text)))),
                if (slot.slot == current)
                  Icon(Icons.check,
                      color: palette.accent,
                      semanticLabel: 'Last slot',
                      size: AppDesign.iconSize),
                const SizedBox(width: AppDesign.spaceMd),
              ])),
      ],
    ]);
  }
}

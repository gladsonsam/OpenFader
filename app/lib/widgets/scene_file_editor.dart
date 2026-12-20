import 'dart:convert';

import 'package:material_ui/material_ui.dart';

import '../core/scene_file.dart';
import '../core/scene_file_files.dart';
import '../ui/console.dart';
import 'inline_feedback.dart';

part 'scene_file_comparison.dart';
part 'scene_file_transfer.dart';

Future<void> openSceneFileEditor(
  BuildContext context,
  SceneFileStore store,
) async {
  await Navigator.of(context).push<void>(
    MaterialPageRoute<void>(
      builder: (_) => SceneFileEditor(store: store),
      fullscreenDialog: true,
    ),
  );
}

class SceneFileEditor extends StatefulWidget {
  final SceneFileStore store;
  const SceneFileEditor({super.key, required this.store});

  @override
  State<SceneFileEditor> createState() => _SceneFileEditorState();
}

typedef _Row = Map<String, dynamic>;
typedef _Target = (String, String);
typedef _OpenChoice = ({List<SceneFileFormat> formats, bool capture});
_Target _target(_Row row) => (row['key'] as String, row['id'] as String);

enum _View { controls, changes, preserved }

class _SceneFileEditorState extends State<SceneFileEditor> {
  final _feedback = InlineFeedbackController();
  final _search = TextEditingController();
  final _headerKey = GlobalKey();
  final _undo = <Map<_Target, Object>>[];
  List<SceneFileFormat> _formats = const [];
  SceneFileSource? _source;
  SceneFileReport? _original;
  SceneFileReport? _current;
  String? _exported;
  Map<_Target, _Row> _fields = {};
  Map<_Target, _Row> _changes = {};
  Map<String, String> _strips = {};
  _View _view = _View.controls;
  String _strip = '';
  bool _busy = false;
  bool _leaving = false;
  String? _capturing;

  bool get _unsaved =>
      (_source?.captured == true || _changes.isNotEmpty) &&
      _current?.text != _exported;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _open();
    });
  }

  @override
  void dispose() {
    _search.dispose();
    _feedback.dispose();
    super.dispose();
  }

  void _display(SceneFileReport report) {
    _current = report;
    _fields = {for (final row in report.fields) _target(row): row};
    _changes = {for (final row in report.changes) _target(row): row};
    _strips = _stripLabels(report);
  }

  Map<String, String> _stripLabels(SceneFileReport report) {
    final strips = <String, String>{};
    for (final field in report.fields) {
      final key = field['key'] as String;
      final label =
          report.processorLabel ?? key.replaceAll('/', ' ').toUpperCase();
      strips.putIfAbsent(key, () => label);
      if (field['id'] == 'name' && field['value'] is String) {
        final name = (field['value'] as String).trim();
        if (name.isNotEmpty) strips[key] = '$label · $name';
      }
    }
    return strips;
  }

  Future<void> _run(Future<void> Function() action, String failure) async {
    if (_busy || _leaving) return;
    _feedback.clear();
    setState(() => _busy = true);
    try {
      await action();
    } on SceneFileException catch (e) {
      if (mounted) _feedback.show(e.message);
    } catch (_) {
      if (mounted) _feedback.show(failure);
    } finally {
      if (mounted) {
        setState(() {
          _busy = false;
          _capturing = null;
        });
      }
    }
  }

  Future<_OpenChoice?> _choose(List<SceneFileFormat> formats) async {
    final mixer = widget.store.currentSceneMixer;
    // Use a single picker unless multiple providers claim the same suffix.
    final extensions = <String>{};
    final distinct = formats.every(
      (f) => f.extensions.every((ext) => extensions.add(ext.toLowerCase())),
    );
    final groups = distinct
        ? [formats]
        : [
            for (final format in formats) [format],
          ];
    if (mixer == null &&
        groups.length == 1 &&
        formats.every((f) => f.capture == null)) {
      return (formats: formats, capture: false);
    }
    return showDialog<_OpenChoice>(
      context: context,
      builder: (context) => SimpleDialog(
        title: const Text('Scenes & presets'),
        children: [
          if (mixer != null && formats.every((f) => f.capture == null))
            ListTile(
              enabled: false,
              leading: const Icon(Icons.tune),
              title: const Text('From mixer'),
              subtitle: Text('Unavailable on $mixer'),
            ),
          for (final format in formats)
            if (format.capture case final source?)
              ListTile(
                leading: const Icon(Icons.tune),
                title: const Text('From mixer'),
                subtitle: Text('${source.label} · Read only'),
                onTap: () =>
                    Navigator.pop(context, (formats: [format], capture: true)),
              ),
          for (final group in groups)
            ListTile(
              leading: const Icon(Icons.folder_open_outlined),
              title: const Text('Open file'),
              subtitle: Text(
                distinct
                    ? extensions.map((ext) => '.$ext').join(' · ')
                    : group.single.label,
              ),
              onTap: () =>
                  Navigator.pop(context, (formats: group, capture: false)),
            ),
        ],
      ),
    );
  }

  Future<void> _open() => _run(() async {
    final formats = await widget.store.sceneFileFormats();
    if (!mounted) return;
    if (formats.isEmpty) {
      throw const SceneFileException('No file formats available.');
    }
    _formats = formats;
    final choice = await _choose(formats);
    if (!mounted) return;
    if (choice != null && choice.capture) {
      final format = choice.formats.single;
      setState(() => _capturing = format.capture!.label);
      final current = await widget.store.captureSceneFile(format);
      if (!mounted) return;
      _source = SceneFileSource.currentMix(format, current.text);
      _original = current;
      _display(current);
      return;
    }
    final file = choice == null
        ? null
        : await SceneFileSource.pick(choice.formats);
    if (!mounted) return;
    if (file == null) {
      if (Navigator.of(context).canPop()) Navigator.of(context).pop();
      return;
    }
    final initial = await widget.store.previewSceneFile(file.format, file.text);
    if (!mounted) return;
    if (initial.text != file.text || initial.changes.isNotEmpty) {
      throw const SceneFileException(
        'The original file could not be verified.',
      );
    }
    _source = file;
    _original = initial;
    _display(initial);
  }, 'Could not open the file.');

  // Capture file identity before a picker or preview. A stable offline
  // session is valid. Switching clients or sessions cancels the pending edit.
  VoidCallback _fileGuard(SceneFileReport expected) {
    final store = widget.store;
    final session = store.sceneFileSession;
    final source = _source;
    final original = _original;
    return () {
      if (!mounted ||
          !identical(widget.store, store) ||
          !identical(_source, source) ||
          !identical(_original, original) ||
          !identical(_current, expected) ||
          session != store.sceneFileSession ||
          ModalRoute.of(context)?.isCurrent != true) {
        throw const SceneFileException('File or session changed. Try again.');
      }
    };
  }

  // Each preview starts from the untouched source. Reverting the last edit
  // therefore restores the exact spelling and spacing of the original file.
  Future<void> _patch(
    SceneFileReport expected,
    Map<_Target, Object> updates, {
    bool undo = false,
  }) async {
    if (_busy || !mounted || !identical(expected, _current)) return;
    await _run(
      () => _stage(expected, updates, undo: undo),
      'Could not preview the edit.',
    );
  }

  Future<void> _stage(
    SceneFileReport expected,
    Map<_Target, Object> updates, {
    bool undo = false,
  }) async {
    final check = _fileGuard(expected);
    final next = <_Target, Object>{
      for (final entry in _changes.entries)
        entry.key: entry.value['to'] as Object,
    };
    final inverse = <_Target, Object>{};
    for (final entry in updates.entries) {
      final current = _fields[entry.key]?['value'];
      if (current == null || current == entry.value) continue;
      inverse[entry.key] = current;
      next[entry.key] = entry.value;
    }
    if (inverse.isEmpty) return;
    final baseline = _original!;
    final edits = <_Target, _Row>{
      for (final field in baseline.fields)
        if (next.containsKey(_target(field)) &&
            next[_target(field)] != field['value'])
          _target(field): {
            'key': field['key'],
            'id': field['id'],
            'from': field['value'],
            'value': next[_target(field)],
          },
    };
    final report = edits.isEmpty
        ? baseline
        : await widget.store.previewSceneFile(
            _source!.format,
            _source!.text,
            edits: edits.values.toList(growable: false),
          );
    check();
    if (report.changes.length != edits.length ||
        report.changes.any((row) {
          final edit = edits[_target(row)];
          return edit == null ||
              edit['from'] != row['from'] ||
              edit['value'] != row['to'];
        })) {
      throw const SceneFileException('The edit could not be verified.');
    }
    if (undo) {
      _undo.removeLast();
    } else {
      _undo.add(inverse);
      if (_undo.length > 100) _undo.removeAt(0);
    }
    _display(report);
  }

  Future<void> _edit(SceneFileReport report, _Row field) async {
    if (_busy || !identical(report, _current)) return;
    final next = await showDialog<Object>(
      context: context,
      builder: (_) => _FieldDialog(field: field, strip: _strips[field['key']]!),
    );
    if (!mounted || next == null) return;
    await _patch(report, {_target(field): next});
  }

  Future<void> _revertAll(SceneFileReport report) async {
    final ok = await showConsoleConfirmation(
      context,
      title: 'Revert all changes?',
      message: 'Restore the original values.',
      confirmLabel: 'Revert',
      danger: true,
    );
    if (ok && mounted) {
      await _patch(report, {
        for (final change in report.changes)
          _target(change): change['from'] as Object,
      });
    }
  }

  Future<void> _exit() async {
    if (_busy || _leaving) return;
    _leaving = true;
    final leave =
        !_unsaved ||
        await showConsoleConfirmation(
          context,
          title: _source?.captured == true
              ? 'Discard capture?'
              : 'Discard changes?',
          message: 'Close without exporting a copy?',
          confirmLabel: 'Discard',
          danger: true,
        );
    _leaving = false;
    if (mounted && leave) Navigator.of(context).pop();
  }

  Future<void> _compare(SceneFileReport report) => _run(() async {
    final format = _source!.format;
    if (!identical(report, _current) || !format.canCompare) return;
    final label = format.capture!.label;
    setState(() => _capturing = label);
    final comparison = await widget.store.compareSceneFile(format, report);
    if (!mounted ||
        !identical(report, _current) ||
        ModalRoute.of(context)?.isCurrent != true) {
      return;
    }
    final at = TimeOfDay.now().format(context);
    await Navigator.of(context).push<void>(
      MaterialPageRoute<void>(
        fullscreenDialog: true,
        builder: (_) => _SceneComparison(
          source: '$label · $at',
          result: comparison,
          strips: _strips,
        ),
      ),
    );
  }, 'Could not compare the scene.');

  Future<void> _export(BuildContext anchor, SceneFileReport report) =>
      _run(() async {
        if (!identical(report, _current) || !anchor.mounted) return;
        final box = anchor.findRenderObject() as RenderBox;
        final origin = box.localToGlobal(Offset.zero) & box.size;
        final result = await _source!.exportCopy(report.text, origin);
        if (mounted && result != null && identical(report, _current)) {
          _exported = report.text;
          _feedback.show(result);
        }
      }, 'Could not export a copy.');

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final report = _current;
    final share = SceneFileSource.usesShareSheet;
    return PopScope<void>(
      canPop: !_busy && !_unsaved,
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop) _exit();
      },
      child: Scaffold(
        backgroundColor: p.background,
        appBar: AppBar(
          backgroundColor: p.panel,
          foregroundColor: p.text,
          titleSpacing: AppDesign.spaceXs,
          leading: IconButton(
            onPressed: _busy ? null : _exit,
            tooltip: 'Close',
            icon: const Icon(Icons.close),
          ),
          title: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                _source?.name ?? 'Scenes & presets',
                style: AppDesign.type(
                  AppDesign.sectionTitle,
                  weight: FontWeight.w600,
                ),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
              if (_source case final file?)
                Text(
                  _capturing != null
                      ? 'Reading $_capturing…'
                      : 'Offline · ${report?.processorLabel ?? file.format.label}',
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: AppDesign.type(AppDesign.caption, color: p.mutedText),
                ),
            ],
          ),
          actions: [
            if (report != null && report.format.transferFrom.isNotEmpty)
              _fileActions(report)
            else if (report != null && report.format.canCompare)
              IconButton(
                tooltip: 'Compare with mixer · Read only',
                icon: const Icon(Icons.compare_arrows),
                onPressed: _busy ? null : () => _compare(report),
              ),
            if (report != null && _undo.isNotEmpty)
              IconButton(
                tooltip: 'Undo',
                icon: const Icon(Icons.undo),
                onPressed: _busy
                    ? null
                    : () => _patch(report, _undo.last, undo: true),
              ),
            if (report != null)
              Builder(
                builder: (anchor) => IconButton(
                  tooltip: share ? 'Share a copy' : 'Save a copy',
                  icon: Icon(
                    share ? Icons.ios_share : Icons.save_alt,
                    color: p.accent,
                  ),
                  onPressed: _busy ? null : () => _export(anchor, report),
                ),
              ),
          ],
        ),
        body: SafeArea(
          top: false,
          child: Center(
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 1140),
              child: LayoutBuilder(
                builder: (context, box) => Column(
                  children: [
                    SizedBox(
                      height: 2,
                      child: _busy
                          ? LinearProgressIndicator(color: p.accent)
                          : null,
                    ),
                    ConstrainedBox(
                      constraints: BoxConstraints(
                        maxHeight: box.maxHeight * .3,
                      ),
                      child: SingleChildScrollView(
                        primary: false,
                        child: InlineFeedbackView(controller: _feedback),
                      ),
                    ),
                    Expanded(
                      child: report == null
                          ? Center(
                              child: _busy
                                  ? _capturing == null
                                        ? null
                                        : Text('Reading $_capturing…')
                                  : ConsoleButton(
                                      label: 'Open file',
                                      icon: Icons.folder_open,
                                      variant: ConsoleButtonVariant.primary,
                                      onPressed: _open,
                                    ),
                            )
                          : _workspace(report, p),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _layoutNotice(SceneLayoutDelta delta, ConsolePalette p) {
    final summary = [
      if (delta.absent.isNotEmpty) '${delta.absent.length} absent',
      if (delta.different > 0) '${delta.different} different',
      if (delta.extra > 0) '${delta.extra} extra',
    ].join(' · ');
    return TextButton.icon(
      icon: Icon(Icons.info_outline, size: 18, color: p.amber),
      label: Text(
        'Layout · $summary',
        style: AppDesign.type(AppDesign.smallLabel, color: p.amber),
      ),
      onPressed: () => showDialog<void>(
        context: context,
        builder: (context) => ConsoleDialog(
          title: 'Compare layouts',
          content: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            mainAxisSize: MainAxisSize.min,
            children: [
              Text('${delta.label} · ${delta.records} reference records'),
              const SizedBox(height: AppDesign.spaceSm),
              const Text(
                'Only supported values are editable. Others appear in Preserved.',
              ),
              if (delta.absent.isNotEmpty) ...[
                const SizedBox(height: AppDesign.spaceMd),
                ExpansionTile(
                  tilePadding: EdgeInsets.zero,
                  childrenPadding: EdgeInsets.zero,
                  expandedAlignment: Alignment.centerLeft,
                  initiallyExpanded: delta.absent.length <= 4,
                  title: Text(
                    'Absent from this file · ${delta.absent.length}',
                    style: AppDesign.type(
                      AppDesign.controlLabel,
                      weight: FontWeight.w600,
                    ),
                  ),
                  children: [
                    Text(
                      delta.absent.join('\n'),
                      style: AppDesign.type(AppDesign.smallLabel),
                    ),
                  ],
                ),
              ],
            ],
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(context),
              child: const Text('Done'),
            ),
          ],
        ),
      ),
    );
  }

  Widget _workspace(SceneFileReport report, ConsolePalette p) {
    return LayoutBuilder(
      builder: (context, box) {
        final single = report.processorLabel != null;
        final preserved =
            report.comparisonFields.isNotEmpty || report.omissions.isNotEmpty;
        final rail =
            _strips.length > 1 &&
            box.maxWidth >= AppDesign.settingsSidebarBreakpoint &&
            _view == _View.controls;
        final strips = [
          ('', 'All strips'),
          for (final entry in _strips.entries) (entry.key, entry.value),
        ];
        final rows = _matching(report);
        // Preserve search focus when the keyboard makes the header scroll.
        final header = Column(
          key: _headerKey,
          mainAxisSize: MainAxisSize.min,
          children: [
            if (report.layout case final layout?) _layoutNotice(layout, p),
            Row(
              children: [
                for (final tab in _View.values)
                  if (tab != _View.preserved || preserved || tab == _view)
                    Expanded(child: _tab(tab, p)),
              ],
            ),
            if (!single ||
                report.fields.length > 20 ||
                _view == _View.preserved)
              _filters(report, rail, strips)
            else if (_view == _View.changes && _changes.length > 1)
              Align(
                alignment: Alignment.centerRight,
                child: TextButton(
                  onPressed: _busy ? null : () => _revertAll(report),
                  child: const Text('Revert all'),
                ),
              ),
          ],
        );
        final pin =
            box.maxHeight >=
            (report.layout == null ? 3 : 4) * AppDesign.settingsRowHeight;
        final body = Column(
          children: [
            if (pin) header,
            Expanded(
              child: CustomScrollView(
                key: ValueKey((_view, _strip)),
                primary: false,
                keyboardDismissBehavior:
                    ScrollViewKeyboardDismissBehavior.onDrag,
                slivers: [
                  if (!pin) SliverToBoxAdapter(child: header),
                  if (rows.isEmpty)
                    SliverFillRemaining(
                      hasScrollBody: false,
                      child: Center(
                        child: Text(
                          _search.text.isNotEmpty
                              ? 'No matches'
                              : switch (_view) {
                                  _View.changes => 'No changes',
                                  _View.preserved => 'No additional fields',
                                  _View.controls => 'No editable controls',
                                },
                          style: AppDesign.type(AppDesign.body, color: p.mutedText),
                        ),
                      ),
                    )
                  else
                    SliverList.builder(
                      itemCount: rows.length,
                      itemBuilder: (_, index) => _row(report, rows, index, p),
                    ),
                ],
              ),
            ),
          ],
        );
        if (single) {
          return Align(
            alignment: Alignment.topCenter,
            child: ConstrainedBox(
              constraints: const BoxConstraints(
                maxWidth: AppDesign.dialogMaxWidth,
              ),
              child: body,
            ),
          );
        }
        if (!rail) return body;
        return Row(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            SizedBox(
              width: 230,
              child: ListView.builder(
                primary: false,
                itemCount: strips.length,
                itemBuilder: (_, index) {
                  final (key, label) = strips[index];
                  return ListTile(
                    selected: _strip == key,
                    selectedColor: p.accent,
                    selectedTileColor: p.selectionFill,
                    title: Text(
                      label,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                    onTap: () => setState(() => _strip = key),
                  );
                },
              ),
            ),
            VerticalDivider(width: 1, color: p.line),
            Expanded(child: body),
          ],
        );
      },
    );
  }

  Widget _filters(
    SceneFileReport report,
    bool rail,
    List<(String, String)> strips,
  ) => Padding(
    padding: AppDesign.panelPadding,
    child: Row(
      children: [
        if (_strips.length > 1 && !rail && _view == _View.controls) ...[
          ConsoleSelect<String>(
            label: 'Strip',
            value: _strip,
            options: strips,
            maxWidth: MediaQuery.sizeOf(context).width * .38,
            onChanged: (key) => setState(() => _strip = key),
          ),
          const SizedBox(width: AppDesign.spaceSm),
        ],
        Expanded(
          child: TextField(
            controller: _search,
            onChanged: (_) => setState(() {}),
            textInputAction: TextInputAction.search,
            decoration: InputDecoration(
              isDense: true,
              prefixIcon: const Icon(Icons.search),
              hintText: switch (_view) {
                _View.preserved => 'Search preserved',
                _View.changes => 'Search edits',
                _View.controls => rail ? 'Search controls or strips' : 'Search',
              },
              suffixIcon: _search.text.isEmpty
                  ? null
                  : IconButton(
                      onPressed: () => setState(_search.clear),
                      tooltip: 'Clear search',
                      icon: const Icon(Icons.clear),
                    ),
            ),
          ),
        ),
        if (_view == _View.changes && _changes.isNotEmpty)
          TextButton(
            onPressed: _busy ? null : () => _revertAll(report),
            child: const Text('Revert all'),
          ),
      ],
    ),
  );

  Widget _row(
    SceneFileReport report,
    List<_Row> rows,
    int index,
    ConsolePalette p,
  ) {
    final row = rows[index];
    if (_view == _View.preserved) return _preserved(row, p);
    if (_view == _View.changes) return _change(report, row, p);
    final control = _control(report, row, p);
    if (report.processorLabel != null ||
        _strip.isNotEmpty ||
        (index > 0 && rows[index - 1]['key'] == row['key'])) {
      return control;
    }
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Container(
          padding: const EdgeInsets.symmetric(
            horizontal: AppDesign.spaceLg,
            vertical: AppDesign.spaceSm,
          ),
          color: p.chip,
          child: Text(
            _strips[row['key']]!,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: AppDesign.type(
              AppDesign.smallLabel,
              color: p.textSecondary,
              weight: FontWeight.w600,
            ),
          ),
        ),
        control,
      ],
    );
  }

  Widget _tab(_View tab, ConsolePalette p) {
    final selected = _view == tab;
    final title = switch (tab) {
      _View.controls => 'Controls',
      _View.changes =>
        _changes.isEmpty ? 'Edits' : 'Edits · ${_changes.length}',
      _View.preserved => 'Preserved',
    };
    return Semantics(
      selected: selected,
      button: true,
      child: InkWell(
        onTap: () => setState(() {
          _view = tab;
          _search.clear();
          FocusScope.of(context).unfocus();
        }),
        child: Container(
          constraints: const BoxConstraints(minHeight: AppDesign.touchTarget),
          alignment: Alignment.center,
          decoration: BoxDecoration(
            border: Border(
              bottom: BorderSide(color: selected ? p.accent : p.line, width: 2),
            ),
          ),
          child: Text(
            title,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: AppDesign.type(
              AppDesign.body,
              color: selected ? p.accent : p.mutedText,
              weight: FontWeight.w600,
            ),
          ),
        ),
      ),
    );
  }

  List<_Row> _matching(SceneFileReport report) {
    final query = _search.text.trim().toLowerCase();
    final rows = switch (_view) {
      _View.controls => report.fields,
      _View.changes => report.changes,
      _View.preserved => <_Row>[
        for (final field in report.comparisonFields)
          {
            'path': field['path'],
            'line': field['line'],
            'reason': '${field['label']} · ${_value(field, field['value'])}',
          },
        ...report.omissions,
      ]..sort((a, b) => (a['line'] as int).compareTo(b['line'] as int)),
    };
    return rows
        .where((row) {
          if (_view == _View.controls &&
              _strip.isNotEmpty &&
              row['key'] != _strip) {
            return false;
          }
          if (query.isEmpty) return true;
          if (_view == _View.preserved) {
            return '${row['path']} ${row['reason']} ${row['line']}'
                .toLowerCase()
                .contains(query);
          }
          final field = _fields[_target(row)]!;
          return '${_strips[field['key']]} ${field['label']} ${field['key']} ${field['id']} ${field['path']}'
              .toLowerCase()
              .contains(query);
        })
        .toList(growable: false);
  }

  Widget _preserved(_Row row, ConsolePalette p) => ListTile(
    title: Text(
      row['path'] as String,
      style: AppDesign.type(AppDesign.controlLabel, color: p.text),
    ),
    subtitle: Text(
      row['reason'] as String,
      style: AppDesign.type(AppDesign.smallLabel, color: p.mutedText),
    ),
    trailing: Text(
      row['count'] == null
          ? 'L${row['line']} · Read only'
          : 'L${row['line']} · ${row['count']} kept',
      style: AppDesign.type(AppDesign.smallLabel, color: p.mutedText),
    ),
  );

  Widget _change(SceneFileReport report, _Row change, ConsolePalette p) {
    final id = _target(change);
    final field = _fields[id]!;
    return ListTile(
      title: Text(
        '${_strips[id.$1]} · ${field['label']}',
        maxLines: 2,
        overflow: TextOverflow.ellipsis,
      ),
      subtitle: Text(
        '${_value(field, change['from'])} → ${_value(field, change['to'])}',
        style: AppDesign.type(AppDesign.body, color: p.accent),
      ),
      trailing: IconButton(
        tooltip: 'Revert this edit',
        icon: const Icon(Icons.restore),
        onPressed: _busy
            ? null
            : () => _patch(report, {id: change['from'] as Object}),
      ),
    );
  }

  Widget _control(SceneFileReport report, _Row field, ConsolePalette p) {
    final id = _target(field);
    final label = field['label'] as String;
    final changed = _changes.containsKey(id);
    final value = field['value'];
    void change(Object next) => _patch(report, {id: next});
    final control = switch (field['kind']) {
      'bool' => ExcludeSemantics(
        child: IgnorePointer(
          child: ConsoleToggle(
            label: label,
            value: value as bool,
            onChanged: _busy ? null : change,
          ),
        ),
      ),
      'choice' => ConsoleSelect<num>(
        label: label,
        value: value as num,
        maxWidth:
            MediaQuery.sizeOf(context).width * .4 > AppDesign.selectMaxWidth
            ? AppDesign.selectMaxWidth
            : MediaQuery.sizeOf(context).width * .4,
        options: [
          for (final option in field['choices'] as List)
            (option['value'] as num, option['label'] as String),
        ],
        onChanged: _busy ? null : change,
      ),
      _ => Expanded(
        child: Text(
          _value(field, value),
          textAlign: TextAlign.right,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: AppDesign.type(
            AppDesign.controlLabel,
            weight: FontWeight.w600,
            color: changed ? p.accent : p.text,
          ),
        ),
      ),
    };
    final editable = field['kind'] == 'text' || field['kind'] == 'number';
    final toggle = field['kind'] == 'bool';
    final row = Material(
      color: changed ? p.selectionFill : p.panel,
      child: InkWell(
        onTap: _busy
            ? null
            : toggle
            ? () => change(!(value as bool))
            : editable
            ? () => _edit(report, field)
            : null,
        child: Container(
          constraints: const BoxConstraints(minHeight: AppDesign.controlHeight),
          padding: const EdgeInsets.symmetric(
            horizontal: AppDesign.spaceLg,
            vertical: AppDesign.spaceXs,
          ),
          decoration: BoxDecoration(
            border: Border(bottom: BorderSide(color: p.line)),
          ),
          child: Row(
            children: [
              Expanded(
                child: Text(
                  label,
                  style: AppDesign.type(
                    AppDesign.controlLabel,
                    color: changed ? p.accent : p.textSecondary,
                  ),
                ),
              ),
              const SizedBox(width: AppDesign.spaceSm),
              control,
              if (editable)
                Icon(
                  Icons.chevron_right,
                  size: AppDesign.iconSize,
                  color: p.mutedText,
                ),
            ],
          ),
        ),
      ),
    );
    return toggle
        ? Semantics(enabled: !_busy, toggled: value as bool, child: row)
        : row;
  }
}

String _value(_Row field, Object? value) {
  if (value is bool) return value ? 'On' : 'Off';
  if (field['kind'] == 'choice') {
    final option = (field['choices'] as List).firstWhere(
      (item) => item['value'] == value,
    );
    return option['label'] as String;
  }
  if (value is String) return value.isEmpty ? '(unnamed)' : value;
  final unit = field['unit'] as String;
  final number = field['silence'] == value ? '−∞' : _number(value as num);
  return unit.isEmpty ? number : '$number $unit';
}

String _number(num value) => value == value.roundToDouble()
    ? value.toInt().toString()
    : value.toString();

class _FieldDialog extends StatefulWidget {
  final _Row field;
  final String strip;
  const _FieldDialog({required this.field, required this.strip});

  @override
  State<_FieldDialog> createState() => _FieldDialogState();
}

class _FieldDialogState extends State<_FieldDialog> {
  late final TextEditingController _input;
  String? _error;
  _Row get field => widget.field;
  bool get _numeric => field['kind'] == 'number';

  @override
  void initState() {
    super.initState();
    final initial = field['value'];
    _input = TextEditingController(
      text: initial is num ? _number(initial) : initial as String,
    );
    _input.selection = TextSelection(
      baseOffset: 0,
      extentOffset: _input.text.length,
    );
  }

  @override
  void dispose() {
    _input.dispose();
    super.dispose();
  }

  num _step(num current, {bool decreasing = false}) {
    final upper = field['step_above'];
    if (upper is Map &&
        upper['at'] is num &&
        upper['step'] is num &&
        (current > upper['at'] || (!decreasing && current == upper['at']))) {
      return upper['step'] as num;
    }
    return field['step'] as num;
  }

  num? get _parsed {
    final raw = _input.text.trim().replaceAll(',', '.');
    if (!RegExp(r'^[+-]?(?:\d+\.?\d*|\.\d+)$').hasMatch(raw)) return null;
    final n = num.tryParse(raw);
    return n != null && n.isFinite ? n : null;
  }

  void _bump(int direction) {
    final value = (_parsed ?? field['value'] as num).clamp(
      field['min'] as num,
      field['max'] as num,
    );
    final step = _step(value, decreasing: direction < 0);
    // A typed value between steps moves to the next valid step in the
    // requested direction. Allow for float error on an exact step.
    final ticks = value / step;
    final base = direction > 0 ? (ticks + 1e-7).floor() : (ticks - 1e-7).ceil();
    final next = (base + direction) * step;
    final digits = step.toString().split('.').elementAtOrNull(1)?.length ?? 0;
    final bounded = next.clamp(field['min'] as num, field['max'] as num);
    _input.text = _number(num.parse(bounded.toStringAsFixed(digits)));
    _input.selection = TextSelection.collapsed(offset: _input.text.length);
    setState(() => _error = null);
  }

  void _submit() {
    if (!_numeric) {
      final limit = field['max_bytes'] as int;
      if (utf8.encode(_input.text).length > limit) {
        setState(() => _error = 'Use at most $limit UTF-8 bytes.');
        return;
      }
      Navigator.pop(context, _input.text);
      return;
    }
    final n = _parsed;
    if (n == null || n < field['min'] || n > field['max']) {
      setState(() => _error = 'Enter a number in range.');
      return;
    }
    final step = _step(n);
    if ((n / step - (n / step).round()).abs() >= 1e-7) {
      setState(() => _error = 'Use steps of ${_number(step)}.');
      return;
    }
    Navigator.pop(context, n);
  }

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final current = _numeric ? _parsed : null;
    return AlertDialog(
      backgroundColor: ConsolePalette.of(context).panel,
      constraints: const BoxConstraints(maxWidth: AppDesign.dialogMaxWidth),
      scrollable: true,
      title: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            widget.strip,
            style: AppDesign.type(AppDesign.caption, color: p.mutedText),
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
          Text(
            field['label'] as String,
            style: AppDesign.type(
              AppDesign.dialogTitle,
              weight: FontWeight.w600,
            ),
          ),
        ],
      ),
      content: SizedBox(
        width: 360,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Row(
              children: [
                if (_numeric)
                  IconButton(
                    tooltip: 'Decrease',
                    icon: const Icon(Icons.remove),
                    onPressed: current != null && current <= field['min']
                        ? null
                        : () => _bump(-1),
                  ),
                Expanded(
                  child: TextField(
                    controller: _input,
                    autofocus: true,
                    keyboardType: _numeric
                        ? const TextInputType.numberWithOptions(
                            signed: true,
                            decimal: true,
                          )
                        : TextInputType.text,
                    textAlign: _numeric ? TextAlign.center : TextAlign.start,
                    decoration: InputDecoration(
                      suffixText: _numeric ? field['unit'] as String : null,
                      errorText: _error,
                      errorMaxLines: 2,
                    ),
                    onChanged: (_) => setState(() => _error = null),
                    onSubmitted: (_) => _submit(),
                  ),
                ),
                if (_numeric)
                  IconButton(
                    tooltip: 'Increase',
                    icon: const Icon(Icons.add),
                    onPressed: current != null && current >= field['max']
                        ? null
                        : () => _bump(1),
                  ),
              ],
            ),
            if (_numeric)
              Padding(
                padding: const EdgeInsets.only(top: AppDesign.spaceSm),
                child: Text(
                  '${_number(field['min'])} – ${_number(field['max'])} · step ${_number(_step(current ?? field['value']))}',
                  style: AppDesign.type(AppDesign.smallLabel, color: p.mutedText),
                ),
              ),
          ],
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(context),
          child: const Text('Cancel'),
        ),
        ConsoleButton(label: 'Set', variant: ConsoleButtonVariant.primary, onPressed: _submit),
      ],
      shape: const RoundedRectangleBorder(borderRadius: AppDesign.radius),
      actionsOverflowButtonSpacing: AppDesign.spaceSm,
      buttonPadding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceXs),
    );
  }
}

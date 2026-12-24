part of 'scene_file_editor.dart';

extension _FileTransferActions on _SceneFileEditorState {
  Widget _fileActions(SceneFileReport report) {
    final sources = _formats.where(
      (format) =>
          format.provider == report.format.provider &&
          report.format.transferFrom.contains(format.format),
    );
    return PopupMenuButton<VoidCallback>(
      enabled: !_busy,
      icon: const Icon(Icons.more_horiz, semanticLabel: 'File actions'),
      tooltip: '',
      onSelected: (action) {
        if (mounted && identical(_current, report)) action();
      },
      itemBuilder: (_) {
        final check = _fileGuard(report);
        return [
          if (sources.isNotEmpty && report.transferSlots.isEmpty)
            const PopupMenuItem(
              enabled: false,
              child: Text('Import · Not complete'),
            )
          else
            for (final format in sources)
              PopupMenuItem(
                value: () => _import(report, format, check),
                child: Text('Import .${format.extensions.join(' / .')}'),
              ),
          if (sources.isEmpty)
            const PopupMenuItem(
              enabled: false,
              child: Text('No compatible file formats'),
            ),
          if (report.format.canCompare)
            PopupMenuItem(
              value: () => _compare(report),
              child: const Text('Compare with mixer'),
            ),
        ];
      },
    );
  }

  Future<void> _import(
    SceneFileReport report,
    SceneFileFormat format,
    VoidCallback check,
  ) => _run(() async {
    check();
    final store = widget.store;
    final destination = _source!;
    if (report.transferSlots.isEmpty) {
      throw const SceneFileException('This file holds no complete gate or compressor.');
    }
    final file = await SceneFileSource.pick([format]);
    if (file == null) return;
    check();
    final source = await store.previewSceneFile(format, file.text);
    check();
    if (!identical(file.format, format) ||
        !identical(source.format, format) ||
        source.text != file.text ||
        source.changes.isNotEmpty) {
      throw const SceneFileException('The file could not be checked. Open it again.');
    }
    final choices = SceneFileTransfer.choices(source, report);
    if (!mounted) return;
    final chosen = await _chooseTransfer(file, destination, choices);
    if (chosen == null) return;
    check();
    if (!choices.contains(chosen)) {
      throw const SceneFileException('Choose a channel again.');
    }
    final updates = await store.previewSceneTransfer(chosen);
    check();
    if (updates.isEmpty) {
      _feedback.show('Shared settings match');
      return;
    }
    // A transfer can restore the original value and disappear from the
    // cumulative Edits tab. Review those local replacements first.
    final replacements = <String>[];
    for (final entry in updates.entries) {
      if (!_changes.containsKey(entry.key)) continue;
      final field = _fields[entry.key]!;
      replacements.add(
        '${field['label']} · ${_value(field, field['value'])} → ${_value(field, entry.value)}',
      );
    }
    if (replacements.isNotEmpty) {
      if (!mounted) return;
      final accept = await showConsoleConfirmation(
        context,
        title: 'Replace local edits?',
        message: replacements.join('\n'),
        confirmLabel: 'Import',
      );
      if (!accept) return;
      check();
    }
    // One undo step, even with earlier local edits. The original stays
    // untouched. Saving a copy is a separate action after review.
    await _stage(report, updates);
    if (!mounted) return;
    _strip = '';
    _search.clear();
    _view = _View.changes;
  }, 'Could not import the processor.');

  Future<SceneFileTransfer?> _chooseTransfer(
    SceneFileSource source,
    SceneFileSource destination,
    List<SceneFileTransfer> choices,
  ) {
    final first = choices.first;
    final toChannel = first.from.relative;
    final strips = toChannel ? _strips : _stripLabels(first.source);
    final direction = toChannel ? 'To channel' : 'From channel';
    final fields = toChannel
        ? _fields
        : {for (final row in first.source.fields) _target(row): row};

    Map<String, String> preserved(SceneTransferSlot channel) {
      final result = <String, String>{};
      for (final entry in channel.preserved.entries) {
        final field = fields[(channel.key, entry.key)]!;
        final value = _value(field, field['value']);
        result[entry.key] =
            '${entry.value} $value · ${toChannel ? 'kept' : 'skipped'}';
      }
      return result;
    }

    // Show a shared exception once. A value that differs or is missing
    // anywhere stays beside its own channel.
    final notes = [for (final choice in choices) preserved(choice.channel)];
    final common = Map.of(notes.first)
      ..removeWhere((key, line) => notes.any((row) => row[key] != line));
    for (final row in notes) {
      row.removeWhere((key, _) => common.containsKey(key));
    }

    return showModalBottomSheet<SceneFileTransfer>(
      context: context,
      isScrollControlled: true,
      showDragHandle: true,
      useSafeArea: true,
      constraints: BoxConstraints(
        maxWidth: AppDesign.dialogMaxWidth,
        maxHeight: MediaQuery.sizeOf(context).height * .78,
      ),
      builder: (context) {
        final p = ConsolePalette.of(context);
        return SafeArea(
          top: false,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Padding(
                padding: AppDesign.panelPadding,
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      '${first.channel.label} · $direction',
                      style: AppDesign.type(
                        AppDesign.sectionTitle,
                        weight: FontWeight.w600,
                      ),
                    ),
                    const SizedBox(height: AppDesign.spaceXs),
                    Row(
                      children: [
                        for (final file in [source, destination]) ...[
                          if (identical(file, destination))
                            Padding(
                              padding: const EdgeInsets.symmetric(
                                horizontal: AppDesign.spaceSm,
                              ),
                              child: Icon(
                                Icons.arrow_forward,
                                size: 16,
                                color: p.accent,
                              ),
                            ),
                          Expanded(
                            child: Text(
                              file.name,
                              maxLines: 2,
                              overflow: TextOverflow.ellipsis,
                              style: AppDesign.type(
                                AppDesign.caption,
                                color: p.mutedText,
                              ),
                            ),
                          ),
                        ],
                      ],
                    ),
                    if (common.isNotEmpty) ...[
                      const SizedBox(height: AppDesign.spaceSm),
                      Text(
                        common.values.join('\n'),
                        style: AppDesign.type(
                          AppDesign.caption,
                          color: p.text,
                        ),
                      ),
                    ],
                  ],
                ),
              ),
              Divider(height: 1, color: p.line),
              Flexible(
                child: ConsoleMoreBelow(child: ListView.builder(
                  shrinkWrap: true,
                  itemCount: choices.length,
                  itemBuilder: (_, index) {
                    final choice = choices[index];
                    return ListTile(
                      title: Text(
                        strips[choice.channel.key]!,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                      subtitle: notes[index].isEmpty
                          ? null
                          : Text(notes[index].values.join('\n')),
                      trailing: const Icon(Icons.chevron_right),
                      onTap: () => Navigator.pop(context, choice),
                    );
                  },
                )),
              ),
            ],
          ),
        );
      },
    );
  }
}

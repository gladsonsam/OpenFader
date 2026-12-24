part of '../settings.dart';

/// How the mixer page of this device looks.
class _LayoutDetail extends StatelessWidget {
  final SettingsStore store;

  /// Null while no mixer is open.
  final VoidCallback? onEdit;
  final void Function(String) toast;
  const _LayoutDetail({
    required this.store,
    required this.onEdit,
    required this.toast,
  });

  @override
  Widget build(BuildContext context) {
    final layouts = store.layouts;
    final ready = layouts.unavailable == null;
    final backups = ready ? layouts.backups : const <LayoutBackup>[];
    return ConsoleForm(
      sections: [
        ConsoleFormSection('Layout', [
          _Line(
            'Edit mixer',
            icon: Icons.chevron_right,
            unavailableReason: onEdit == null ? 'Open a mixer first' : null,
            onTap: (_) => onEdit?.call(),
          ),
        ]),
        if (ready) ...[
          ConsoleFormSection('Setups', [
            for (final setup in layouts.setups)
              _Line(
                setup.name,
                semanticLabel: 'Setup ${setup.name}',
                value: setup.id == layouts.setup ? 'In use' : '',
                icon: Icons.more_horiz,
                onTap: (key) => _setup(context, key, setup),
              ),
            _Line(
              'New setup',
              icon: Icons.add,
              onTap: (_) async {
                final name = await _name(context);
                if (name == null) return;
                await layouts.addSetup(name);
                toast('“$name” is in use');
              },
            ),
          ]),
          ConsoleFormSection('Starting layouts', [
            for (final start in StartLayout.values)
              _Line(
                start.label,
                semanticLabel: 'Starting layout ${start.label}',
                onTap: (_) => _startFrom(context, start),
              ),
          ]),
          ConsoleFormSection('Layout file', [
            _Line(
              'Save to a file',
              onTap: (_) async {
                if (await layouts.save()) toast('Layout saved');
              },
            ),
            _Line(
              'Open a file',
              onTap: (_) async {
                final picked = await layouts.pick();
                if (picked == null || !context.mounted) return;
                final mixer = layouts.mixer;
                final fit = layouts.fitOf(picked.file);
                final open = await showConsoleConfirmation(
                  context,
                  title: 'Open this layout?',
                  message:
                      '“${picked.name}” replaces the pages, strips, buttons and colors of this mixer. ${fit == null ? '' : '$fit '}You can go back to the present layout.',
                  confirmLabel: 'Open layout',
                );
                if (open == true) {
                  toast(await layouts.open(picked.file, on: mixer));
                }
              },
            ),
            if (layouts.canShare)
              _Line(
                'Share',
                onTap: (_) async {
                  if (await layouts.share()) toast('Layout shared');
                },
              ),
          ]),
        ],
        if (layouts.hasPrevious || backups.isNotEmpty)
          ConsoleFormSection('Earlier', [
            if (layouts.hasPrevious)
              _Line(
                'Go back to previous layout',
                onTap: (_) async {
                  await layouts.goBack();
                  toast('Previous layout is back');
                },
              ),
            if (backups.isNotEmpty)
              _Line(
                'Earlier layouts',
                icon: Icons.arrow_drop_down,
                onTap: (key) => _earlier(context, key, backups),
              ),
          ]),
      ],
    );
  }

  Future<void> _startFrom(BuildContext context, StartLayout start) async {
    final mixer = store.layouts.mixer;
    final open = await showConsoleConfirmation(
      context,
      title: 'Use this layout?',
      message:
          'The starting layout for ${start.label.toLowerCase()} replaces the present one. You can go back to the present layout.',
      confirmLabel: 'Use layout',
    );
    if (open != true) return;
    await store.layouts.startFrom(start, on: mixer);
    toast('${start.label} layout is on');
  }

  Future<void> _earlier(
    BuildContext context,
    BuildContext anchor,
    List<LayoutBackup> backups,
  ) async {
    String when(DateTime at) {
      final words = MaterialLocalizations.of(context);
      final time = words.formatTimeOfDay(
        TimeOfDay.fromDateTime(at),
        alwaysUse24HourFormat: MediaQuery.alwaysUse24HourFormatOf(context),
      );
      final today = DateUtils.isSameDay(at, DateTime.now());
      return '${today ? 'Today' : words.formatShortMonthDay(at)}, $time';
    }

    final chosen = await showAnchoredMenu<LayoutBackup>(anchor, [
      for (final backup in backups)
        PopupMenuItem(
          value: backup,
          child: Text(
            '${when(backup.at)} · ${backup.setup}',
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        ),
    ]);
    if (chosen == null || !context.mounted) return;
    final mixer = store.layouts.mixer;
    final fit = store.layouts.fitOf(chosen.file);
    final open = await showConsoleConfirmation(
      context,
      title: 'Open this layout?',
      message:
          'The layout from ${when(chosen.at)} replaces the present one. ${fit == null ? '' : '$fit '}You can go back to the present layout.',
      confirmLabel: 'Open layout',
    );
    if (open == true) {
      toast(await store.layouts.open(chosen.file, on: mixer));
    }
  }

  Future<String?> _name(BuildContext context, [LayoutSetup? setup]) async {
    final name = await showConsoleTextInput(
      context,
      title: setup == null ? 'New setup' : 'Rename setup',
      fieldLabel: 'Setup name',
      hintText: 'Person or venue',
      initialValue: setup?.name ?? '',
      confirmLabel: setup == null ? 'Add' : 'Rename',
      maxLength: 36,
      validate: (value) {
        final name = value.trim().toLowerCase();
        if (name.isEmpty) return 'Enter a name.';
        return store.layouts.setups.any(
              (other) =>
                  other.id != setup?.id && other.name.toLowerCase() == name,
            )
            ? 'Choose a different name.'
            : null;
      },
    );
    return name?.trim();
  }

  Future<void> _setup(
    BuildContext context,
    BuildContext anchor,
    LayoutSetup setup,
  ) async {
    final layouts = store.layouts;
    final used = setup.id == layouts.setup;
    final action = await showAnchoredMenu<Future<void> Function()>(anchor, [
      if (!used)
        PopupMenuItem(
          value: () async {
            // Only one of another mixer has something to say.
            final fit = switch (setup.file) {
              final file? when file.from != null => layouts.fitOf(file),
              _ => null,
            };
            if (fit != null) {
              final use = await showConsoleConfirmation(
                context,
                title: 'Use this setup?',
                message: '“${setup.name}” was made on another mixer. $fit',
                confirmLabel: 'Use setup',
              );
              if (use != true) return;
            }
            await layouts.useSetup(setup);
            toast('“${setup.name}” is in use');
          },
          child: const Text('Use'),
        ),
      PopupMenuItem(
        value: () async {
          final name = await _name(context, setup);
          if (name != null) await layouts.renameSetup(setup, name);
        },
        child: const Text('Rename'),
      ),
      if (!used)
        PopupMenuItem(
          value: () async {
            final delete = await showConsoleConfirmation(
              context,
              title: 'Delete “${setup.name}”?',
              message: 'Its layout stays in Earlier layouts for a while.',
              confirmLabel: 'Delete setup',
            );
            if (delete != true) return;
            await layouts.deleteSetup(setup);
            toast('“${setup.name}” deleted');
          },
          child: const Text('Delete'),
        ),
    ]);
    await action?.call();
  }
}

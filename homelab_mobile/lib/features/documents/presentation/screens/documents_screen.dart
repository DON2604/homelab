import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:http/http.dart' as http;
import 'package:intl/intl.dart';
import 'package:open_filex/open_filex.dart';
import 'package:path_provider/path_provider.dart';
import 'package:homelab_mobile/core/theme/app_theme.dart';
import 'package:homelab_mobile/features/gallery/domain/models/media_item.dart';
import 'package:homelab_mobile/features/gallery/presentation/providers/media_provider.dart';

/// Documents folder: PDFs, Office files and text files shared by the server.
/// Opened from the home screen, which sets [mediaFilterProvider] first.
class DocumentsScreen extends ConsumerStatefulWidget {
  const DocumentsScreen({super.key});

  @override
  ConsumerState<DocumentsScreen> createState() => _DocumentsScreenState();
}

class _DocumentsScreenState extends ConsumerState<DocumentsScreen> {
  final _scrollController = ScrollController();
  final _opening = <String>{};

  @override
  void initState() {
    super.initState();
    _scrollController.addListener(() {
      final position = _scrollController.position;
      if (position.pixels >= position.maxScrollExtent - 200) {
        ref.read(mediaNotifierProvider.notifier).loadMore();
      }
    });
  }

  @override
  void dispose() {
    _scrollController.dispose();
    super.dispose();
  }

  Future<void> _open(MediaItem item) async {
    if (_opening.contains(item.filename)) return;
    setState(() => _opening.add(item.filename));
    final messenger = ScaffoldMessenger.of(context);
    try {
      final file = await _download(item);
      final result = await OpenFilex.open(file.path);
      if (result.type != ResultType.done) {
        messenger.showSnackBar(
          SnackBar(
            content: Text(
              result.type == ResultType.noAppToOpen
                  ? 'No app on this phone can open .${item.extension} files'
                  : 'Could not open ${item.filename}: ${result.message}',
            ),
          ),
        );
      }
    } catch (e) {
      messenger.showSnackBar(
        SnackBar(content: Text('Could not download ${item.filename}: $e')),
      );
    } finally {
      if (mounted) setState(() => _opening.remove(item.filename));
    }
  }

  /// Downloads into the app's cache, reusing an earlier download of the same
  /// size.
  Future<File> _download(MediaItem item) async {
    final dir = Directory('${(await getTemporaryDirectory()).path}/documents');
    await dir.create(recursive: true);
    final file = File('${dir.path}/${item.filename}');
    if (await file.exists() && await file.length() == item.size) return file;

    final client = http.Client();
    try {
      final response = await client
          .send(http.Request('GET', Uri.parse(item.fullUrl)))
          .timeout(const Duration(seconds: 30));
      if (response.statusCode != 200) {
        throw HttpException('server answered ${response.statusCode}');
      }
      final partial = File('${file.path}.part');
      await response.stream.pipe(partial.openWrite());
      return await partial.rename(file.path);
    } finally {
      client.close();
    }
  }

  @override
  Widget build(BuildContext context) {
    final asyncState = ref.watch(mediaNotifierProvider);
    final total = asyncState.valueOrNull?.total ?? 0;
    final theme = Theme.of(context);

    return Scaffold(
      backgroundColor: AppTheme.background,
      appBar: AppBar(
        title: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          mainAxisSize: MainAxisSize.min,
          children: [
            Text(
              MediaFilter.documents.label,
              style: theme.textTheme.titleLarge,
            ),
            if (total > 0)
              Text('$total items', style: theme.textTheme.labelSmall),
          ],
        ),
      ),
      body: RefreshIndicator(
        color: AppTheme.accent,
        backgroundColor: AppTheme.surface,
        onRefresh: () => ref.read(mediaNotifierProvider.notifier).refresh(),
        child: asyncState.when(
          loading: () => const Center(child: CircularProgressIndicator()),
          error: (err, _) => _Message(
            icon: Icons.wifi_off_rounded,
            text: 'Could not load documents\n$err',
            onRetry: () => ref.read(mediaNotifierProvider.notifier).refresh(),
          ),
          data: (state) {
            if (state.items.isEmpty) {
              return const _Message(
                icon: Icons.folder_open_rounded,
                text:
                    'No documents found.\nPDF, Word, PowerPoint, Excel and '
                    'text files in the shared folders show up here.',
              );
            }
            return ListView.separated(
              controller: _scrollController,
              physics: const AlwaysScrollableScrollPhysics(),
              padding: const EdgeInsets.symmetric(vertical: 8),
              itemCount: state.items.length + (state.isLoadingMore ? 1 : 0),
              separatorBuilder: (_, _) => const Divider(height: 1, indent: 72),
              itemBuilder: (context, index) {
                if (index >= state.items.length) {
                  return const Padding(
                    padding: EdgeInsets.all(16),
                    child: Center(
                      child: CircularProgressIndicator(strokeWidth: 2),
                    ),
                  );
                }
                final item = state.items[index];
                return _DocumentTile(
                  item: item,
                  opening: _opening.contains(item.filename),
                  onTap: () => _open(item),
                );
              },
            );
          },
        ),
      ),
    );
  }
}

class _DocumentTile extends StatelessWidget {
  const _DocumentTile({
    required this.item,
    required this.opening,
    required this.onTap,
  });

  final MediaItem item;
  final bool opening;
  final VoidCallback onTap;

  static final _date = DateFormat('d MMM yyyy');

  (IconData, Color) get _style => switch (item.extension) {
    'pdf' => (Icons.picture_as_pdf_rounded, const Color(0xFFE0645C)),
    'doc' ||
    'docx' ||
    'odt' ||
    'rtf' => (Icons.article_rounded, const Color(0xFF4A9FE0)),
    'ppt' ||
    'pptx' ||
    'pps' ||
    'ppsx' ||
    'odp' => (Icons.slideshow_rounded, const Color(0xFFE59A3C)),
    'xls' ||
    'xlsx' ||
    'ods' ||
    'csv' => (Icons.table_chart_rounded, const Color(0xFF3FB27F)),
    'epub' => (Icons.menu_book_rounded, const Color(0xFFB07CD6)),
    _ => (Icons.text_snippet_rounded, AppTheme.onSurface),
  };

  @override
  Widget build(BuildContext context) {
    final (icon, color) = _style;
    return ListTile(
      onTap: onTap,
      leading: Container(
        width: 44,
        height: 44,
        decoration: BoxDecoration(
          color: color.withAlpha(40),
          borderRadius: BorderRadius.circular(10),
        ),
        child: Icon(icon, color: color),
      ),
      title: Text(
        item.filename,
        maxLines: 2,
        overflow: TextOverflow.ellipsis,
        style: Theme.of(
          context,
        ).textTheme.bodyMedium?.copyWith(color: AppTheme.onBackground),
      ),
      subtitle: Text(
        '${item.extension.toUpperCase()} • ${item.formattedSize} • '
        '${_date.format(item.modifiedAt)}',
        style: Theme.of(context).textTheme.labelSmall,
      ),
      trailing: opening
          ? const SizedBox(
              width: 20,
              height: 20,
              child: CircularProgressIndicator(strokeWidth: 2),
            )
          : const Icon(Icons.open_in_new_rounded, size: 20),
    );
  }
}

class _Message extends StatelessWidget {
  const _Message({required this.icon, required this.text, this.onRetry});

  final IconData icon;
  final String text;
  final VoidCallback? onRetry;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    // Scrollable so pull-to-refresh works on empty and error states too.
    return ListView(
      physics: const AlwaysScrollableScrollPhysics(),
      padding: const EdgeInsets.all(32),
      children: [
        const SizedBox(height: 80),
        Icon(icon, size: 64, color: theme.colorScheme.outline),
        const SizedBox(height: 16),
        Text(
          text,
          style: theme.textTheme.bodyMedium,
          textAlign: TextAlign.center,
        ),
        if (onRetry != null) ...[
          const SizedBox(height: 24),
          Center(
            child: FilledButton.icon(
              onPressed: onRetry,
              icon: const Icon(Icons.refresh_rounded),
              label: const Text('Retry'),
            ),
          ),
        ],
      ],
    );
  }
}

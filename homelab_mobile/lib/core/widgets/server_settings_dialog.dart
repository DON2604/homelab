import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:http/http.dart' as http;
import 'package:homelab_mobile/core/constants/api_constants.dart';
import 'package:homelab_mobile/core/theme/app_theme.dart';
import 'package:homelab_mobile/core/widgets/qr_scanner_screen.dart';

/// Asks for the server address, checks it answers `GET /` with
/// `{"status": "ok"}`, and saves it. Resolves to `true` when a new address was
/// saved.
Future<bool> showServerSettingsDialog(BuildContext context) async {
  final saved = await showDialog<bool>(
    context: context,
    barrierDismissible: ApiConstants.hasServer,
    builder: (_) => const _ServerSettingsDialog(),
  );
  return saved ?? false;
}

class _ServerSettingsDialog extends StatefulWidget {
  const _ServerSettingsDialog();

  @override
  State<_ServerSettingsDialog> createState() => _ServerSettingsDialogState();
}

class _ServerSettingsDialogState extends State<_ServerSettingsDialog> {
  late final TextEditingController _controller = TextEditingController(
    text: ApiConstants.baseUrl,
  );
  bool _checking = false;
  String? _error;

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  Future<String?> _check(String url) async {
    try {
      final response = await http
          .get(Uri.parse(url))
          .timeout(const Duration(seconds: 8));
      if (response.statusCode != 200) {
        return 'Server answered with HTTP ${response.statusCode}';
      }
      final json = jsonDecode(response.body);
      if (json is Map && json['status'] == 'ok') return null;
      return 'That address is not a Homelab server';
    } catch (e) {
      return 'Could not reach the server. Check the address and that your '
          'phone is on the same Wi-Fi (or use the public tunnel URL).';
    }
  }

  Future<void> _save() async {
    final url = ApiConstants.normalizeUrl(_controller.text);
    if (url.isEmpty) {
      setState(() => _error = 'Enter the server address');
      return;
    }
    setState(() {
      _checking = true;
      _error = null;
    });
    final error = await _check(url);
    if (!mounted) return;
    if (error != null) {
      setState(() {
        _checking = false;
        _error = error;
      });
      return;
    }
    await ApiConstants.setBaseUrl(url);
    if (mounted) Navigator.pop(context, true);
  }

  Future<void> _scan() async {
    final text = await scanServerQr(context);
    if (text == null || !mounted) return;
    final url = ApiConstants.normalizeUrl(text);
    final uri = Uri.tryParse(url);
    if (uri == null || !uri.hasAuthority || !uri.scheme.startsWith('http')) {
      setState(() => _error = 'That QR code is not a server address');
      return;
    }
    _controller.text = url;
    await _save();
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return AlertDialog(
      backgroundColor: AppTheme.surface,
      title: const Text('Server'),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            'Scan the QR code on the Homelab server page on your PC, or '
            'type the address, e.g. http://192.168.1.10:8000, or its public '
            'tunnel URL.',
            style: theme.textTheme.bodyMedium,
          ),
          const SizedBox(height: 16),
          SizedBox(
            width: double.infinity,
            child: OutlinedButton.icon(
              onPressed: _checking ? null : _scan,
              icon: const Icon(Icons.qr_code_scanner_rounded),
              label: const Text('Scan QR code'),
            ),
          ),
          const SizedBox(height: 16),
          TextField(
            controller: _controller,
            enabled: !_checking,
            autofocus: true,
            keyboardType: TextInputType.url,
            autocorrect: false,
            onSubmitted: (_) => _save(),
            decoration: InputDecoration(
              labelText: 'Server address',
              hintText: 'http://192.168.1.10:8000',
              errorText: _error,
              errorMaxLines: 3,
              border: const OutlineInputBorder(),
            ),
          ),
        ],
      ),
      actions: [
        if (ApiConstants.hasServer)
          TextButton(
            onPressed: _checking ? null : () => Navigator.pop(context, false),
            child: const Text('Cancel'),
          ),
        FilledButton(
          onPressed: _checking ? null : _save,
          child: _checking
              ? const SizedBox(
                  width: 18,
                  height: 18,
                  child: CircularProgressIndicator(strokeWidth: 2),
                )
              : const Text('Connect'),
        ),
      ],
    );
  }
}

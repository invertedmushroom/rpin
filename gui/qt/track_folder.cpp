#include <QApplication>
#include <QDialog>
#include <QDialogButtonBox>
#include <QFormLayout>
#include <QJsonArray>
#include <QJsonDocument>
#include <QLabel>
#include <QLineEdit>
#include <QPushButton>
#include <QVBoxLayout>

#include <cstdio>

int main(int argc, char *argv[])
{
    if (argc != 3) {
        std::fputs("Usage: rpin-dialog <folder> <suggested-name>\n", stderr);
        return 2;
    }
    const QString folder = QString::fromUtf8(argv[1]);
    const QString suggestedName = QString::fromUtf8(argv[2]);
    // Pass only the program name to Qt so a path cannot become a Qt option.
    int qtArgc = 1;
    char *qtArgv[] = {argv[0], nullptr};
    QApplication application(qtArgc, qtArgv);
    application.setApplicationName(QStringLiteral("Rootpin"));

    QDialog dialog;
    dialog.setWindowTitle(QStringLiteral("Rootpin - Track Folder"));

    auto *folderLabel = new QLabel(folder, &dialog);
    folderLabel->setTextFormat(Qt::PlainText);
    folderLabel->setWordWrap(true);
    auto *name = new QLineEdit(suggestedName, &dialog);
    auto *tags = new QLineEdit(&dialog);
    auto *buttons = new QDialogButtonBox(QDialogButtonBox::Ok | QDialogButtonBox::Cancel, &dialog);
    QObject::connect(buttons, &QDialogButtonBox::accepted, &dialog, &QDialog::accept);
    QObject::connect(buttons, &QDialogButtonBox::rejected, &dialog, &QDialog::reject);

    auto *fields = new QFormLayout;
    fields->addRow(QStringLiteral("&Name"), name);
    fields->addRow(QStringLiteral("&Tags (optional)"), tags);
    auto *layout = new QVBoxLayout(&dialog);
    layout->addWidget(folderLabel);
    layout->addLayout(fields);
    layout->addWidget(buttons);
    dialog.setMinimumWidth(400);
    QWidget::setTabOrder(name, tags);
    QWidget::setTabOrder(tags, buttons->button(QDialogButtonBox::Ok));
    QWidget::setTabOrder(buttons->button(QDialogButtonBox::Ok), buttons->button(QDialogButtonBox::Cancel));
    name->setFocus();
    name->selectAll();

    if (dialog.exec() != QDialog::Accepted) {
        return 1;
    }
    const auto response = QJsonDocument(QJsonArray{name->text(), tags->text()}).toJson(QJsonDocument::Compact);
    if (std::puts(response.constData()) == EOF || std::fflush(stdout) == EOF) {
        std::fputs("Could not write the Track Folder response.\n", stderr);
        return 2;
    }
    return 0;
}

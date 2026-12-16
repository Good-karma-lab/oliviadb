       IDENTIFICATION DIVISION.
       PROGRAM-ID. DLIPGM.
      * DL/I calls as IMS programs have them: no argument count.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01  GU-FUNC    PIC X(4) VALUE 'GU  '.
       01  GN-FUNC    PIC X(4) VALUE 'GN  '.
       01  GHU-FUNC   PIC X(4) VALUE 'GHU '.
       01  ISRT-FUNC  PIC X(4) VALUE 'ISRT'.
       01  DLET-FUNC  PIC X(4) VALUE 'DLET'.
       01  REC-SSA    PIC X(9) VALUE 'REC      '.
       01  REC-Q.
           05 FILLER  PIC X(19) VALUE 'REC     (RKEY    = '.
           05 Q-KEY   PIC X(4).
           05 FILLER  PIC X     VALUE ')'.
       01  REC-IO     PIC X(20).
       LINKAGE SECTION.
       01  DBPCB.
           05 DBD-NAME   PIC X(8).
           05 SEG-LEVEL  PIC X(2).
           05 STATUS-CD  PIC X(2).
           05 FILLER     PIC X(28).
       PROCEDURE DIVISION USING DBPCB.
           MOVE 'K001first' TO REC-IO
           CALL 'CBLTDLI' USING ISRT-FUNC DBPCB REC-IO REC-SSA
           DISPLAY 'ISRT ' STATUS-CD
           MOVE 'K002second' TO REC-IO
           CALL 'CBLTDLI' USING ISRT-FUNC DBPCB REC-IO REC-SSA
           DISPLAY 'ISRT ' STATUS-CD
           MOVE 'K003third' TO REC-IO
           CALL 'CBLTDLI' USING ISRT-FUNC DBPCB REC-IO REC-SSA
           DISPLAY 'ISRT ' STATUS-CD
           MOVE 'K002' TO Q-KEY
           CALL 'CBLTDLI' USING GU-FUNC DBPCB REC-IO REC-Q
           DISPLAY 'GU   ' STATUS-CD ' ' REC-IO
           MOVE 'K999' TO Q-KEY
           CALL 'CBLTDLI' USING GU-FUNC DBPCB REC-IO REC-Q
           DISPLAY 'GU   ' STATUS-CD
           MOVE 'K002' TO Q-KEY
           CALL 'CEETDLI' USING GU-FUNC DBPCB REC-IO REC-Q
           DISPLAY 'GU   ' STATUS-CD ' ' REC-IO
           CALL 'CBLTDLI' USING GN-FUNC DBPCB REC-IO
           DISPLAY 'GN   ' STATUS-CD ' ' REC-IO
           CALL 'CBLTDLI' USING GN-FUNC DBPCB REC-IO
           DISPLAY 'GN   ' STATUS-CD
           MOVE 'K001' TO Q-KEY
           CALL 'CBLTDLI' USING GHU-FUNC DBPCB REC-IO REC-Q
           CALL 'CBLTDLI' USING DLET-FUNC DBPCB REC-IO
           DISPLAY 'DLET ' STATUS-CD
           CALL 'CBLTDLI' USING GU-FUNC DBPCB REC-IO REC-Q
           DISPLAY 'GU   ' STATUS-CD
           GOBACK.
